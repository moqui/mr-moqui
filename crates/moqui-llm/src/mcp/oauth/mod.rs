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

//! OAuth 2.1 for the MCP server (docs/ai/MCP.md "OAuth"; plans/agent-code/08-MCP-Tools.md 1.4, moved to the framework):
//! Moqui is the authorization server of its own `/mcp`, so a client such as claude.ai's custom connectors signs each
//! person in with their own account. Off by default (`llm-facade/mcp@oauth-enabled`), and only while the server is on;
//! everything here answers 404 otherwise.
//!
//! - **Metadata**: the protected resource metadata (RFC 9728) at `/.well-known/oauth-protected-resource` and
//!   `.../mcp`, and the authorization server metadata (RFC 8414) at `/.well-known/oauth-authorization-server`.
//! - **Clients** are public (no secret, PKCE S256 required): registered at `POST /oauth/mcp/register` (RFC 7591,
//!   counted against the client address's tarpit), or known by a Client ID Metadata Document, a `client_id` that is an
//!   https URL, fetched with no redirect, a small size cap and a short timeout to a public address only, cached on an
//!   `AgentMcpOAuthClient` row and fetched again after a day. A redirect URI is an exact string: https, or http to
//!   loopback, to a host `oauth-redirect-hosts` allows.
//! - **Consent**: `GET /oauth/mcp/authorize` (the webroot screen `oauth/mcp`, `consent::show_authorize`) checks the
//!   request (an error before the redirect URI is known good is shown, never redirected), signs the browser in through
//!   the ordinary login when it is not (its second factor and identity providers apply), and asks the user, on a page
//!   no other site can frame, to let the client in at an access level: read only, or ask before changes. The answer is
//!   a POST with the session's token (`consent::decide_authorize`): a single-use code, stored hashed, good for
//!   `oauth-code-seconds`, bound to the client, the PKCE challenge, the redirect URI and the resource.
//! - **Tokens**: `POST /oauth/mcp/token` ([`token`]): the code for an access token, a `UserLoginKey` of the user with
//!   the scope `mcp` (which only the MCP server's login takes), named `<client> (MCP)` in the user's devices and good
//!   for `oauth-access-minutes`, and a refresh token, stored hashed, that rotates on each use until the grant's hard
//!   end (`oauth-refresh-days` after the code's exchange). A code used twice, or a refresh token used after its
//!   successor was issued, revokes the grant and ends its access token.
//! - **Keys of a client** (`keys.rs`, `proof.rs`), for a client that asks, or every one by `oauth-require-dpop` and
//!   `oauth-require-client-key`: tokens bound to its key by DPoP (RFC 9449), which are then taken with a proof alone, and
//!   token requests it signs (`private_key_jwt`, RFC 7523).
//! - **The resource side** ([`grant_of_key`]): an `mcp` key signs in at `/mcp` only while its grant is live, and its
//!   access level travels with the call (read only: no tool that may change data is listed or runs).
//!
//! The clients and their registration are in `clients.rs`, the authorization request and the consent page in
//! `consent.rs`, the token endpoint and revocation in `token.rs`; the settings, the metadata, the resource side and
//! the upkeep are here.

use std::collections::BTreeMap;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::{Origin, Reply};
use crate::text_of;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

mod clients;
mod consent;
mod keys;
mod proof;
mod token;

pub use clients::{check_cimd_url, check_redirect, cimd_client, client_of, register, Client};
pub use consent::{
    challenge_of, check_authorize, issue_code, refusal_location, Authorize, AuthorizeParams, Refusal, AUTHORIZE_PATH,
};
pub use keys::ClientAuth;
pub(crate) use proof::dpop;
pub use proof::ALGORITHMS;
pub use token::{exchange, revoke_grant, token, Tokens};

pub const CLIENT: &str = "moqui.agent.AgentMcpOAuthClient";
pub const GRANT: &str = "moqui.agent.AgentMcpOAuthGrant";
const LOGIN_KEY: &str = "moqui.security.UserLoginKey";
/// The access levels of a grant (`AgentMcpOAuthAccess`).
pub const READ_ONLY: &str = "AgoaRead";
pub const ASK: &str = "AgoaAsk";
/// The one scope this server grants.
pub const SCOPE: &str = moqui_core::user::MCP_KEY_SCOPE;
/// The conf element of the settings.
const CONF: &str = "llm-facade/mcp";
/// A client no grant uses is removed this long after it was made or last used ([`clean_mcp_oauth`]).
const UNUSED_CLIENT_MILLIS: i64 = 24 * 3_600_000;
/// An ended grant is kept this long, so a reused code or refresh token is still known as one.
const ENDED_GRANT_MILLIS: i64 = 24 * 3_600_000;
/// A grant's `lastUsedDate` is written at most this often.
const USE_NOTE_MILLIS: i64 = 5 * 60_000;

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

/// Which clients are taken (`oauth-registration`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    /// Registered clients and metadata document clients.
    Open,
    /// Metadata document clients alone.
    CimdOnly,
    /// No new client; those known stay.
    Off,
}

/// The OAuth settings, read from the running conf on each request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub access_minutes: i64,
    pub refresh_days: i64,
    pub code_seconds: i64,
    pub registration: Registration,
    /// The hosts a redirect URI may name; empty for any https host and http to loopback.
    pub redirect_hosts: Vec<String>,
    /// Only tokens bound to a client's key are given and taken (`oauth-require-dpop`).
    pub require_dpop: bool,
    /// Only clients that sign their token requests are taken (`oauth-require-client-key`).
    pub require_client_key: bool,
}

impl Settings {
    pub fn of(factory: &ExecutionContextFactory) -> Self {
        let number = |name: &str, default: i64, max: i64| {
            let text = factory.conf_setting(CONF, name);
            match text.trim().parse::<i64>() {
                Ok(value) if (1..=max).contains(&value) => value,
                _ if text.trim().is_empty() => default,
                _ => {
                    tracing::error!("{CONF}@{name} is {text:?}, not a number from 1 to {max}; {default} is used");
                    default
                }
            }
        };
        let registration = match factory.conf_setting(CONF, "oauth-registration").trim() {
            "" | "open" => Registration::Open,
            "cimd-only" => Registration::CimdOnly,
            "off" => Registration::Off,
            other => {
                tracing::error!("{CONF}@oauth-registration is {other:?}, not open, cimd-only or off; off is used");
                Registration::Off
            }
        };
        Self {
            access_minutes: number("oauth-access-minutes", 60, 24 * 60),
            refresh_days: number("oauth-refresh-days", 30, 3650),
            code_seconds: number("oauth-code-seconds", 60, 600),
            registration,
            // claude.ai when the conf names none at all; empty, none (loopback redirects alone)
            redirect_hosts: factory
                .conf_setting_if_set(CONF, "oauth-redirect-hosts")
                .unwrap_or_else(|| DEFAULT_REDIRECT_HOSTS.to_string())
                .split(',')
                .map(|host| host.trim().to_ascii_lowercase())
                .filter(|host| !host.is_empty())
                .collect(),
            require_dpop: factory.conf_flag(CONF, "oauth-require-dpop", false),
            require_client_key: factory.conf_flag(CONF, "oauth-require-client-key", false),
        }
    }
}

/// Whether OAuth is served: the MCP server is on and so is its `oauth-enabled`.
pub fn enabled(factory: &ExecutionContextFactory) -> bool {
    super::enabled(factory) && factory.conf_flag(CONF, "oauth-enabled", false) && !public_url_has_path(factory)
}

/// The redirect hosts when the conf names none (`oauth-redirect-hosts`).
pub const DEFAULT_REDIRECT_HOSTS: &str = "claude.ai";

/// Whether the MCP server's `public-url` has a path (`https://example.com/moqui`): OAuth is then off, logged once,
/// since its metadata would be at path-inserted well-known URLs (RFC 8414 §3.1, RFC 9728 §3.1) this server does not
/// route.
fn public_url_has_path(factory: &ExecutionContextFactory) -> bool {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let has_path = crate::facade(factory)
        .conf()
        .mcp
        .public_url
        .as_deref()
        .and_then(|url| url::Url::parse(url).ok())
        .is_some_and(|url| !matches!(url.path(), "" | "/"));
    if has_path && !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::error!(
            "llm-facade/mcp@public-url has a path, so the MCP server's OAuth is off: its metadata would be at \
             path-inserted well-known URLs this server does not route; serve Moqui at the root of its host"
        );
    }
    has_path
}

/// Log, as the agent runtime starts, an OAuth that is on without the MCP server's `public-url`: its issuer and resource
/// then come from each request's `Host` (and a believed proxy's headers), which production must not rely on.
pub fn check_conf(factory: &ExecutionContextFactory) {
    if enabled(factory) && crate::facade(factory).conf().mcp.public_url.is_none() {
        tracing::error!(
            "llm-facade/mcp@oauth-enabled is on with no llm-facade/mcp@public-url: the OAuth issuer and resource come \
             from each request's Host; set public-url to the server's https base in production"
        );
    }
}

/// The MCP endpoint's URL, the resource of every token (RFC 8707).
pub fn resource_url(base: &str) -> String {
    format!("{base}/mcp")
}

/// The token endpoint's URL, which a proof made for it names.
pub fn token_url(base: &str) -> String {
    format!("{base}/oauth/mcp/token")
}

/// The URL of the endpoint's protected resource metadata, which a 401 names.
pub fn resource_metadata_url(base: &str) -> String {
    format!("{base}/.well-known/oauth-protected-resource/mcp")
}

/// The protected resource metadata of `/mcp` (RFC 9728).
pub fn protected_resource(base: &str, settings: &Settings) -> Json {
    let mut metadata = json!({
        "resource": resource_url(base),
        "authorization_servers": [base],
        "scopes_supported": [SCOPE],
        "bearer_methods_supported": ["header"],
        "dpop_signing_alg_values_supported": proof::ALGORITHMS,
        "resource_name": "Moqui",
    });
    if settings.require_dpop {
        metadata["dpop_bound_access_tokens_required"] = json!(true);
    }
    metadata
}

/// The authorization server metadata (RFC 8414): no registration endpoint and no metadata documents when
/// registration is off.
pub fn authorization_server(base: &str, settings: &Settings) -> Json {
    let registration = settings.registration;
    let methods: &[&str] = if settings.require_client_key {
        &[keys::PRIVATE_KEY_JWT]
    } else {
        &["none", keys::PRIVATE_KEY_JWT]
    };
    let mut metadata = json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}{AUTHORIZE_PATH}"),
        "token_endpoint": token_url(base),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": methods,
        "token_endpoint_auth_signing_alg_values_supported": proof::ALGORITHMS,
        "dpop_signing_alg_values_supported": proof::ALGORITHMS,
        "scopes_supported": [SCOPE],
        "authorization_response_iss_parameter_supported": true,
    });
    if registration == Registration::Open {
        metadata["registration_endpoint"] = json!(format!("{base}/oauth/mcp/register"));
    }
    if registration != Registration::Off {
        metadata["client_id_metadata_document_supported"] = json!(true);
    }
    metadata
}

/// A metadata document by its request path (`/.well-known/oauth-protected-resource`, its `/mcp` form, or
/// `/.well-known/oauth-authorization-server`): public, cacheable for an hour, readable from any origin; 404 while OAuth
/// is off.
pub fn document(factory: &ExecutionContextFactory, path: &str, origin: &Origin) -> Reply {
    if !enabled(factory) {
        return not_found();
    }
    let base = super::base_url(factory, origin);
    let body = match path.trim_end_matches('/') {
        "/.well-known/oauth-protected-resource" | "/.well-known/oauth-protected-resource/mcp" => {
            protected_resource(&base, &Settings::of(factory))
        }
        "/.well-known/oauth-authorization-server" => authorization_server(&base, &Settings::of(factory)),
        _ => return not_found(),
    };
    super::server::public_reply(body.to_string(), "application/json")
}

fn not_found() -> Reply {
    Reply::json(
        404,
        &json!({"error": "not_found", "error_description": "OAuth is off on this server"}),
    )
}

/// An error of the registration or token endpoint (RFC 6749 §5.2, RFC 7591 §3.2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthError {
    pub status: u16,
    pub error: &'static str,
    pub description: String,
}

impl OAuthError {
    pub fn new(status: u16, error: &'static str, description: impl Into<String>) -> Self {
        Self {
            status,
            error,
            description: description.into(),
        }
    }

    fn request(description: impl Into<String>) -> Self {
        Self::new(400, "invalid_request", description)
    }

    fn grant(description: impl Into<String>) -> Self {
        Self::new(400, "invalid_grant", description)
    }

    fn server(description: impl Into<String>) -> Self {
        Self::new(500, "server_error", description)
    }

    pub fn reply(&self) -> Reply {
        let mut reply = endpoint_reply(
            self.status,
            &json!({"error": self.error, "error_description": self.description}),
        );
        if self.status == 401 {
            reply = reply.with_header("www-authenticate", "Basic realm=\"mcp-oauth\"");
        }
        reply
    }
}

/// A response of the registration or token endpoint: JSON, never cached, readable from any origin (no cookie is read
/// or set).
fn endpoint_reply(status: u16, body: &Json) -> Reply {
    Reply::json(status, body)
        .with_header("pragma", "no-cache")
        .with_header("access-control-allow-origin", "*")
}

/// The CORS preflight of the registration and token endpoints.
pub fn preflight() -> Reply {
    Reply {
        status: 204,
        headers: vec![
            ("access-control-allow-origin".to_string(), "*".to_string()),
            ("access-control-allow-methods".to_string(), "POST, OPTIONS".to_string()),
            (
                "access-control-allow-headers".to_string(),
                "Content-Type, Authorization, DPoP, MCP-Protocol-Version".to_string(),
            ),
            ("access-control-max-age".to_string(), "3600".to_string()),
        ],
        body: String::new(),
    }
}

fn now() -> i64 {
    moqui_core::user::now_millis()
}

fn stamp(millis: i64) -> Value {
    moqui_core::user::stamp_value(millis)
}

fn millis(row: &EntityValue, field: &str) -> Option<i64> {
    row.get(field).and_then(crate::millis_of)
}

fn authz_off() -> Option<impl Drop> {
    ExecutionContext::with_current(ExecutionContext::disable_authz)
}

pub(crate) fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    consent::register_services(map)?;
    rust_service!(map, clean_mcp_oauth)?;
    rust_service!(map, revoke_mcp_oauth_grant)?;
    rust_service!(map, delete_mcp_oauth_client)?;
    Ok(())
}

// ---- the resource side ----

/// What a live grant lets an `mcp` key do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub grant_id: String,
    /// `AgoaRead`: no tool that may change data is listed or runs.
    pub read_only: bool,
    /// The thumbprint of the client's key its tokens are bound to (RFC 9449): the token is good with a proof alone.
    pub bound_to: Option<String>,
}

/// The live grant whose current access token is the key of `hash` (an `mcp` key's): none when it is revoked, past its
/// end or unknown. Notes its use now and then.
///
/// # Errors
///
/// When the grant cannot be read.
pub fn grant_of_key(facade: &EntityFacade, hash: &str) -> Result<Option<Access>, Error> {
    let _authz = authz_off();
    let Some(grant) = facade
        .find(GRANT)?
        .eq("loginKey", Value::string(hash))
        .condition(Condition::is_null("revokedDate"))
        .use_cache(false)
        .one()?
    else {
        return Ok(None);
    };
    let at = now();
    if millis(&grant, "refreshExpireDate").is_none_or(|end| at > end) {
        return Ok(None);
    }
    let grant_id = text_of(&grant, "mcpOAuthGrantId").unwrap_or_default();
    if millis(&grant, "lastUsedDate").is_none_or(|used| at - used > USE_NOTE_MILLIS) {
        let noted = facade
            .find(GRANT)?
            .eq("mcpOAuthGrantId", Value::string(&grant_id))
            .update_all([("lastUsedDate".to_string(), stamp(at))]);
        if let Err(error) = noted {
            tracing::warn!("the MCP OAuth grant {grant_id}'s use was not noted: {error}");
        }
    }
    Ok(Some(Access {
        read_only: text_of(&grant, "accessLevelEnumId").as_deref() != Some(ASK),
        bound_to: text_of(&grant, "dpopThumbprint"),
        grant_id,
    }))
}

/// The grant whose current access token is the key of `hash`, whether or not it is live.
///
/// # Errors
///
/// When the rows cannot be read.
pub(crate) fn grant_with_key(facade: &EntityFacade, hash: &str) -> Result<Option<String>, Error> {
    let grant = facade
        .find(GRANT)?
        .eq("loginKey", Value::string(hash))
        .use_cache(false)
        .disable_authz()
        .one()?;
    Ok(grant.and_then(|grant| text_of(&grant, "mcpOAuthGrantId")))
}

/// Whether the grant `grant_id` is `user_id`'s and live: not revoked, nor past its end.
///
/// # Errors
///
/// When the rows cannot be read.
pub(crate) fn grant_stands(facade: &EntityFacade, grant_id: &str, user_id: &str) -> Result<bool, Error> {
    let grant = facade
        .find(GRANT)?
        .eq("mcpOAuthGrantId", Value::string(grant_id))
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_null("revokedDate"))
        .use_cache(false)
        .disable_authz()
        .one()?;
    Ok(grant.is_some_and(|grant| millis(&grant, "refreshExpireDate").is_some_and(|end| now() <= end)))
}

/// The live grants of `user_id` ([`grant_stands`]), the newest first: the id, what the client is called and when it was let in.
///
/// # Errors
///
/// When the rows cannot be read.
pub(crate) fn live_grants(facade: &EntityFacade, user_id: &str) -> Result<Vec<(String, String, Option<Value>)>, Error> {
    let _authz = authz_off();
    let grants = facade
        .find(GRANT)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_null("revokedDate"))
        .condition(Condition::greater("refreshExpireDate", stamp(now())))
        .order_by("approvedDate", true)
        .use_cache(false)
        .list()?;
    let mut live = Vec::new();
    for grant in grants.values() {
        let client = facade
            .find(CLIENT)?
            .eq(
                "mcpOAuthClientId",
                Value::string(text_of(grant, "mcpOAuthClientId").unwrap_or_default()),
            )
            .one()?;
        live.push((
            text_of(grant, "mcpOAuthGrantId").unwrap_or_default(),
            client
                .map(|row| Client::of_row(&row).display_name())
                .unwrap_or_default(),
            grant.get("approvedDate").cloned(),
        ));
    }
    Ok(live)
}

// ---- upkeep and administration ----

/// `clean#McpOAuth` (the job `clean_McpOAuth_hourly`): delete the grants that ended (revoked, past their hard end, or
/// whose code was never taken) a day ago, then the clients no grant uses that were made or last used a day ago.
/// Out: `grants` and `clients`, the numbers deleted.
fn clean_mcp_oauth(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (grants, clients) = clean(facade, now())?;
    Ok(BTreeMap::from([
        ("grants".to_string(), Value::I64(grants)),
        ("clients".to_string(), Value::I64(clients)),
    ]))
}

/// [`clean_mcp_oauth`] at `at`.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn clean(facade: &EntityFacade, at: i64) -> Result<(i64, i64), Error> {
    let _authz = authz_off();
    let before = stamp(at - ENDED_GRANT_MILLIS);
    let mut grants = 0;
    for condition in [
        Condition::less("revokedDate", before.clone()),
        Condition::less("refreshExpireDate", before.clone()),
        Condition::and(vec![
            Condition::is_null("refreshExpireDate"),
            Condition::less("codeExpireDate", before.clone()),
        ]),
    ] {
        match facade.find(GRANT)?.condition(condition).delete_all() {
            Ok(deleted) => grants += deleted,
            Err(error) => tracing::error!("ended MCP OAuth grants were not deleted: {error}"),
        }
    }
    // the access tokens a refresh or a revoke ended, kept a day so a device list read before still names their grant
    match facade
        .find(LOGIN_KEY)?
        .eq("scope", Value::string(SCOPE))
        .condition(Condition::less("thruDate", before.clone()))
        .delete_all()
    {
        Ok(_) => {}
        Err(error) => tracing::error!("ended MCP access tokens were not deleted: {error}"),
    }
    let mut clients = 0;
    let rows = facade.find(CLIENT)?.list()?;
    for row in rows.iter() {
        let used = millis(row, "lastUsedDate")
            .or_else(|| millis(row, "createdDate"))
            .unwrap_or(0);
        if at - used < UNUSED_CLIENT_MILLIS {
            continue;
        }
        let client_id = text_of(row, "mcpOAuthClientId").unwrap_or_default();
        match delete_unused(facade, row, &client_id) {
            Ok(true) => clients += 1,
            Ok(false) => {}
            Err(error) => tracing::error!("the unused MCP OAuth client {client_id} was not deleted: {error}"),
        }
    }
    Ok((grants, clients))
}

/// Delete a client's row when no grant names it: whether it did.
fn delete_unused(facade: &EntityFacade, row: &EntityValue, client_id: &str) -> Result<bool, Error> {
    if facade
        .find(GRANT)?
        .eq("mcpOAuthClientId", Value::string(client_id))
        .count()?
        > 0
    {
        return Ok(false);
    }
    row.delete(facade)?;
    Ok(true)
}

fn admin() -> bool {
    if moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        return true;
    }
    ExecutionContext::with_current(|ec| {
        ec.message()
            .add_error("this needs the AgentAdmin permission".to_string())
    });
    false
}

fn param(parameters: &Parameters, name: &str) -> String {
    parameters
        .get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

/// `revoke#McpOAuthGrant` (System › LLM › MCP OAuth, AgentAdmin): end a grant and its access token.
fn revoke_mcp_oauth_grant(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if admin() {
        revoke_grant(facade, &param(parameters, "grantId"));
    }
    Ok(BTreeMap::new())
}

/// `delete#McpOAuthClient` (AgentAdmin): revoke every grant of a client, then delete them and it.
fn delete_mcp_oauth_client(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !admin() {
        return Ok(BTreeMap::new());
    }
    let client_id = param(parameters, "clientId");
    let _authz = authz_off();
    let grants = facade
        .find(GRANT)?
        .eq("mcpOAuthClientId", Value::string(&client_id))
        .list()?;
    for grant in grants.iter() {
        revoke_grant(facade, &text_of(grant, "mcpOAuthGrantId").unwrap_or_default());
    }
    facade
        .find(GRANT)?
        .eq("mcpOAuthClientId", Value::string(&client_id))
        .delete_all()?;
    facade
        .find(CLIENT)?
        .eq("mcpOAuthClientId", Value::string(&client_id))
        .delete_all()?;
    Ok(BTreeMap::new())
}

#[cfg(test)]
mod tests;
