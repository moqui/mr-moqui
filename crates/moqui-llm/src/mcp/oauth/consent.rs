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

//! The authorization request of an MCP OAuth client and the consent page (docs/ai/MCP.md "OAuth"): the webroot screen
//! `oauth/mcp`, whose transitions call `show#Authorize` and `decide#Authorize`.

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::clients::{client_key_hash, new_id, uri_host};
use super::keys::ClientAuth;
use super::{
    authz_off, check_redirect, client_of, enabled, now, resource_url, stamp, Client, Settings, ASK, CLIENT, GRANT,
    READ_ONLY, SCOPE,
};
use crate::mcp::Origin;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_core::transaction::TransactionAttribute;

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

/// The session's authorization request while the browser signs in.
const PENDING: &str = "moquiMcpOAuthPending";
/// Where the consent page is, and where its form posts.
pub const AUTHORIZE_PATH: &str = "/oauth/mcp/authorize";
const CONFIRM_PATH: &str = "/oauth/mcp/authorizeConfirm";
/// The longest `state` passed through.
const MAX_STATE: usize = 500;

pub(super) fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, show_authorize)?;
    rust_service!(map, decide_authorize)?;
    Ok(())
}

/// The parameters of an authorization request (RFC 6749 §4.1.1, RFC 7636, RFC 8707), as the consent page's form
/// carries them back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthorizeParams {
    pub response_type: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub state: String,
    pub resource: String,
    pub scope: String,
    /// The thumbprint of the key the code is for (RFC 9449 §10), if the client names it here.
    pub dpop_jkt: String,
}

const PARAM_NAMES: [&str; 9] = [
    "response_type",
    "client_id",
    "redirect_uri",
    "code_challenge",
    "code_challenge_method",
    "state",
    "resource",
    "scope",
    "dpop_jkt",
];

impl AuthorizeParams {
    pub fn from_parameters(parameters: &Parameters) -> Self {
        let text = |name: &str| {
            parameters
                .get(name)
                .filter(|value| !is_empty(value))
                .map(to_plain_string)
                .unwrap_or_default()
        };
        Self {
            response_type: text("response_type"),
            client_id: text("client_id"),
            redirect_uri: text("redirect_uri"),
            code_challenge: text("code_challenge"),
            code_challenge_method: text("code_challenge_method"),
            state: text("state"),
            resource: text("resource"),
            scope: text("scope"),
            dpop_jkt: text("dpop_jkt"),
        }
    }

    fn values(&self) -> [&str; 9] {
        [
            &self.response_type,
            &self.client_id,
            &self.redirect_uri,
            &self.code_challenge,
            &self.code_challenge_method,
            &self.state,
            &self.resource,
            &self.scope,
            &self.dpop_jkt,
        ]
    }

    fn to_json(&self) -> Json {
        let mut map = serde_json::Map::new();
        for (name, value) in PARAM_NAMES.iter().zip(self.values()) {
            map.insert((*name).to_string(), json!(value));
        }
        Json::Object(map)
    }

    fn from_json(json: &Json) -> Self {
        let mut parameters = Parameters::new();
        for name in PARAM_NAMES {
            if let Some(text) = json.get(name).and_then(Json::as_str) {
                parameters.insert(name.to_string(), Value::string(text));
            }
        }
        Self::from_parameters(&parameters)
    }

    fn hidden_fields(&self) -> String {
        PARAM_NAMES
            .iter()
            .zip(self.values())
            .map(|(name, value)| format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\">", escape(value)))
            .collect()
    }
}

/// Why an authorization request is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Before the client and its redirect URI are known good: shown on the page, never redirected.
    Page(String),
    /// Sent back to the client's redirect URI with `error` and the request's `state`, when the client is `verified` (a
    /// metadata document client, whose host stands behind it); a registered client's is shown on the page too, so no
    /// one registers a client to use this server as a redirector.
    Redirect {
        redirect_uri: String,
        error: &'static str,
        description: String,
        state: String,
        verified: bool,
    },
}

/// A checked authorization request: its client and the redirect URI the answer goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authorize {
    pub client: Client,
    pub redirect_uri: String,
    pub params: AuthorizeParams,
}

/// Whether `challenge` is an S256 challenge: 43 base64url characters.
fn challenge_ok(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A PKCE verifier (RFC 7636 §4.1): 43 to 128 of its unreserved characters.
pub(super) fn verifier_ok(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
}

/// The S256 challenge of a verifier.
pub fn challenge_of(verifier: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()))
}

/// Whether `scope` asks for nothing but this server's one scope.
pub(super) fn scope_ok(scope: &str) -> bool {
    scope.split_whitespace().all(|part| part == SCOPE)
}

/// Check an authorization request against its client, in the order RFC 6749 §4.1.2.1 asks: the client and the
/// redirect URI first (a refusal of either is shown on the page), then the rest (sent back to the client).
///
/// # Errors
///
/// The [`Refusal`].
pub fn check_authorize(
    facade: &EntityFacade,
    base: &str,
    params: &AuthorizeParams,
    settings: &Settings,
) -> Result<Authorize, Refusal> {
    let client = client_of(facade, &params.client_id, settings).map_err(Refusal::Page)?;
    let redirect_uri = if params.redirect_uri.is_empty() {
        match client.redirect_uris.as_slice() {
            [only] => only.clone(),
            _ => return Err(Refusal::Page("redirect_uri is missing".to_string())),
        }
    } else if client.redirect_uris.contains(&params.redirect_uri) {
        params.redirect_uri.clone()
    } else {
        return Err(Refusal::Page(format!(
            "{} is not a redirect URI of this client",
            params.redirect_uri
        )));
    };
    // a redirect URI kept from before is held to the hosts allowed now
    check_redirect(&redirect_uri, &settings.redirect_hosts).map_err(Refusal::Page)?;
    let state: String = params.state.chars().take(MAX_STATE).collect();
    let back = |error: &'static str, description: &str| Refusal::Redirect {
        redirect_uri: redirect_uri.clone(),
        error,
        description: description.to_string(),
        state: state.clone(),
        verified: client.cimd,
    };
    if params.state.len() > MAX_STATE {
        return Err(back("invalid_request", "the state is too long"));
    }
    if params.response_type != "code" {
        return Err(back("unsupported_response_type", "response_type must be code"));
    }
    if params.code_challenge_method != "S256" || !challenge_ok(&params.code_challenge) {
        return Err(back(
            "invalid_request",
            "PKCE is required: an S256 code_challenge with code_challenge_method S256",
        ));
    }
    if !params.resource.is_empty() && params.resource != resource_url(base) {
        return Err(back("invalid_target", "the resource is not this server's MCP endpoint"));
    }
    if !scope_ok(&params.scope) {
        return Err(back("invalid_scope", "the scope may be mcp only"));
    }
    // a thumbprint is written as a challenge is: the base64url of a SHA-256
    if !params.dpop_jkt.is_empty() && !challenge_ok(&params.dpop_jkt) {
        return Err(back(
            "invalid_request",
            "dpop_jkt is not the SHA-256 thumbprint of a key",
        ));
    }
    if settings.require_client_key && client.auth == ClientAuth::Public {
        return Err(back(
            "unauthorized_client",
            "this server takes only clients with a key (private_key_jwt)",
        ));
    }
    Ok(Authorize {
        client,
        redirect_uri,
        params: params.clone(),
    })
}

/// `redirect_uri` with `pairs` added to its query.
fn with_query(redirect_uri: &str, pairs: &[(&str, &str)]) -> String {
    let query: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs.iter().filter(|(_, value)| !value.is_empty()))
        .finish();
    let separator = if redirect_uri.contains('?') { '&' } else { '?' };
    format!("{redirect_uri}{separator}{query}")
}

/// Where a refusal or a decision sends the browser: the redirect URI with `error` (or `code`), `state` and `iss`.
pub fn refusal_location(base: &str, refusal: &Refusal) -> Option<String> {
    match refusal {
        Refusal::Page(_) => None,
        Refusal::Redirect {
            redirect_uri,
            error,
            description,
            state,
            ..
        } => Some(with_query(
            redirect_uri,
            &[
                ("error", error),
                ("error_description", description),
                ("state", state),
                ("iss", base),
            ],
        )),
    }
}

/// The base URL of the current web request, as the metadata documents of the same request would name it.
fn request_base(factory: &ExecutionContextFactory) -> String {
    let origin = moqui_core::web::origin::current_request_origin(factory).unwrap_or_default();
    crate::mcp::base_url(
        factory,
        &Origin {
            https: origin.https,
            believed: origin.believed,
            host: origin.host,
            forwarded_proto: origin.forwarded_proto,
            forwarded_host: origin.forwarded_host,
            forwarded_port: origin.forwarded_port,
        },
    )
}

fn factory() -> Option<std::sync::Arc<ExecutionContextFactory>> {
    ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
}

/// The headers of the consent page and its redirects: never in a frame, never cached.
fn page_headers(content_type: Option<&str>) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = [
        // no form-action: a browser would hold the form's redirect to the program's own address to it
        (
            "Content-Security-Policy",
            "default-src 'none'; style-src 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
        ),
        ("X-Frame-Options", "DENY"),
        ("Cache-Control", "no-store"),
        ("Referrer-Policy", "no-referrer"),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .collect();
    if let Some(content_type) = content_type {
        headers.push(("Content-Type".to_string(), content_type.to_string()));
    }
    headers
}

fn send_page(status: u16, title: &str, body: &str) {
    let html = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width\"><title>{title}</title></head><body style=\"font-family:sans-serif;\
         max-width:34em;margin:10vh auto;padding:0 1em;line-height:1.4\"><h1 style=\"font-size:1.4em\">{title}</h1>\
         {body}</body></html>"
    );
    moqui_core::web::send_bytes_with_headers(
        status,
        page_headers(Some("text/html; charset=utf-8")),
        html.into_bytes(),
    );
}

fn send_redirect(location: &str) {
    let mut headers = page_headers(None);
    headers.push(("Location".to_string(), location.to_string()));
    moqui_core::web::send_bytes_with_headers(302, headers, Vec::new());
}

/// `text` for HTML.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The authorization request a call names: its parameters, else the one the session kept while the browser signed in.
fn request_params(parameters: &Parameters) -> Option<AuthorizeParams> {
    let params = AuthorizeParams::from_parameters(parameters);
    if !params.client_id.is_empty() {
        return Some(params);
    }
    let kept = moqui_core::user::session::session_attribute(PENDING)?;
    serde_json::from_str::<Json>(&kept)
        .ok()
        .map(|json| AuthorizeParams::from_json(&json))
}

/// The longest authorization request kept in the session while the browser signs in.
const MAX_PENDING: usize = 8 * 1024;
/// How recent a sign-in a consent needs, as `require#RecentAuth` asks of every lasting credential.
const RECENT_AUTH_MILLIS: i64 = 5 * 60_000;

/// Whether the signed-in user may connect an MCP client: the MCP server's permissions.
fn may_connect() -> bool {
    let permitted = |permission: &str| moqui_core::user::has_permission(permission).unwrap_or(false);
    permitted("McpServerUse") && permitted("AgentUse")
}

fn signed_in_user() -> Option<String> {
    moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
}

/// Keep the request in the session and send the browser through the ordinary sign-in (its second factor and identity
/// providers), back to the consent page.
fn sign_in_first(params: &AuthorizeParams) {
    let kept = params.to_json().to_string();
    if kept.len() > MAX_PENDING {
        send_page(400, "This connection cannot be made", "<p>The request is too long.</p>");
        return;
    }
    moqui_core::user::session::set_session_attribute(PENDING, Some(&kept));
    send_redirect(&format!("/Login?returnTo={}", url_encode(AUTHORIZE_PATH)));
}

/// `show#Authorize` (`GET /oauth/mcp/authorize`): sign the browser in when it is not (the request kept in the session
/// meanwhile; nothing is checked or fetched for a browser nobody signed in to), then check the request and ask the user
/// to let the client in.
fn show_authorize(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(factory) = factory().filter(|factory| enabled(factory)) else {
        send_page(404, "Not found", "<p>OAuth is off on this server.</p>");
        return Ok(BTreeMap::new());
    };
    let Some(params) = request_params(parameters) else {
        send_page(
            400,
            "Nothing to authorize",
            "<p>No client asked to connect. Start again from the app you are connecting.</p>",
        );
        return Ok(BTreeMap::new());
    };
    if signed_in_user().is_none() {
        sign_in_first(&params);
        return Ok(BTreeMap::new());
    }
    moqui_core::user::session::set_session_attribute(PENDING, None);
    let base = request_base(&factory);
    let settings = Settings::of(&factory);
    // the permissions first: nothing of a client is checked or fetched for one who may not connect
    if !may_connect() {
        not_allowed();
        return Ok(BTreeMap::new());
    }
    let checked = match check_authorize(facade, &base, &params, &settings) {
        Ok(checked) => checked,
        Err(refusal) => {
            refuse(&base, &refusal);
            return Ok(BTreeMap::new());
        }
    };
    let reauth = (!moqui_core::user::recent_auth(RECENT_AUTH_MILLIS)).then(|| Reauth::asking(None, false, Vec::new()));
    consent_page(&checked, &settings, reauth.as_ref(), ASK)
}

fn not_allowed() {
    send_page(
        403,
        "Not allowed",
        "<p>Your account may not connect MCP clients: it needs the McpServerUse and AgentUse permissions (the \
         AGENT_MCP_USERS group). Ask an administrator.</p>",
    );
}

/// What the consent page asks of a user whose sign-in is not recent: the password, and the code of a second factor
/// when it was asked, with a button to send one to each email or SMS factor (`sendable`), and for an account with no
/// password here a code mailed to its verified address (`email_code`).
struct Reauth {
    note: Option<String>,
    code_wanted: bool,
    sendable: Vec<moqui_core::user::SendableFactor>,
    email_code: bool,
}

impl Reauth {
    fn asking(note: Option<String>, code_wanted: bool, sendable: Vec<moqui_core::user::SendableFactor>) -> Self {
        let email_code = signed_in_user()
            .and_then(|user_id| moqui_core::user::reauth_email_code_offered(&user_id).ok())
            .unwrap_or(false);
        Self {
            note,
            code_wanted: code_wanted || email_code,
            sendable,
            email_code,
        }
    }
}

/// The consent page: the client, where the browser goes back to, the user, the access levels, Allow and Deny; with
/// `reauth`, the password (and code) to confirm who the user is, and a sign-out for an account with none here.
fn consent_page(checked: &Authorize, settings: &Settings, reauth: Option<&Reauth>, access: &str) -> Out {
    let username = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
    let token = moqui_core::user::csrf_token().map_err(Error::from)?;
    let client = &checked.client;
    let redirect_host = uri_host(&checked.redirect_uri)
        .map(|(_, host)| host)
        .unwrap_or_default();
    let who = if client.cimd {
        let host = uri_host(&client.client_id).map(|(_, host)| host).unwrap_or_default();
        format!(
            "<strong><bdi>{}</bdi></strong>, described by <strong>{}</strong>",
            escape(&client.display_name()),
            escape(&host)
        )
    } else {
        format!(
            "<strong><bdi>{}</bdi></strong> (the name it gave when it registered; not verified)",
            escape(&client.display_name())
        )
    };
    let hidden = format!(
        "{}<input type=\"hidden\" name=\"moquiSessionToken\" value=\"{}\">",
        checked.params.hidden_fields(),
        escape(&token)
    );
    let (confirm, sign_out, allow) = match reauth {
        None => (String::new(), String::new(), "Allow"),
        Some(reauth) => {
            let note = reauth
                .note
                .as_deref()
                .map(|note| format!("<p><strong>{}</strong></p>", escape(note)))
                .unwrap_or_default();
            let code = if reauth.code_wanted {
                "<p><label>Code <input name=\"code\" autocomplete=\"one-time-code\" inputmode=\"numeric\"></label></p>"
            } else {
                ""
            };
            let mut send: String = reauth
                .sendable
                .iter()
                .map(|factor| {
                    format!(
                        "<button type=\"submit\" name=\"sendFactor\" value=\"{}\">Send a code to {}</button> ",
                        escape(&factor.factor_id),
                        escape(&factor.label)
                    )
                })
                .collect();
            if reauth.email_code {
                send.push_str(
                    "<button type=\"submit\" name=\"decision\" value=\"sendEmailCode\">Mail me a code</button>",
                );
            }
            // a form of their own, after Allow: Enter in the code field submits Allow, never a send
            let send = if send.is_empty() {
                send
            } else {
                format!(
                    "<form method=\"post\" action=\"{CONFIRM_PATH}\">{hidden}\
                     <input type=\"hidden\" name=\"access\" value=\"{}\"><p>{send}</p></form>",
                    escape(access)
                )
            };
            let asked = if reauth.email_code {
                "You signed in a while ago: confirm it is you with a code mailed to your address."
            } else {
                "You signed in a while ago: enter your password (and, when your account asks, the code of your \
                 authenticator app, or one sent to your email or phone) to confirm it is you."
            };
            let password = if reauth.email_code {
                ""
            } else {
                "<p><label>Password <input type=\"password\" name=\"password\" \
                 autocomplete=\"current-password\"></label></p>"
            };
            (
                format!("{note}<p>{asked}</p>{password}{code}"),
                format!(
                    "{send}<form method=\"post\" action=\"{CONFIRM_PATH}\">{hidden}<p>No password here (you sign in \
                     with another provider)? <button type=\"submit\" name=\"decision\" value=\"signOut\">Sign out \
                     and sign in again</button></p></form>"
                ),
                "Confirm and allow",
            )
        }
    };
    let (ask_checked, read_checked) = if access == READ_ONLY {
        ("", " checked")
    } else {
        (" checked", "")
    };
    let body = format!(
        "<p>{who} wants to use the tools of this Moqui server as <strong>{}</strong>, with your permissions.</p>\
         <p>After you decide, your browser goes back to <strong>{}</strong>. Continue only if you started this from \
         that app.</p>\
         <form method=\"post\" action=\"{CONFIRM_PATH}\">{hidden}\
         <fieldset style=\"border:1px solid #ccc;padding:.6em 1em\"><legend>Access</legend>\
         <p><label><input type=\"radio\" name=\"access\" value=\"{ASK}\"{ask_checked}> Ask before changes: it reads \
         what you can read; each change waits for your approval in Moqui</label></p>\
         <p><label><input type=\"radio\" name=\"access\" value=\"{READ_ONLY}\"{read_checked}> Read only: no tool that \
         may change anything</label></p></fieldset>\
         <p>The connection lasts up to {} days; you can end it any time in your account's devices.</p>{confirm}\
         <p><button type=\"submit\" name=\"decision\" value=\"approve\">{allow}</button> \
         <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button></p></form>{sign_out}",
        escape(&username),
        escape(&redirect_host),
        settings.refresh_days,
    );
    send_page(200, "Connect an MCP client", &body);
    Ok(BTreeMap::new())
}

/// Show a refusal on the page, or, for a verified client, send it back to the client.
fn refuse(base: &str, refusal: &Refusal) {
    let shown = |why: &str, error: Option<&str>| {
        let code = error
            .map(|error| format!(" <code>{}</code>", escape(error)))
            .unwrap_or_default();
        send_page(
            400,
            "This connection cannot be made",
            &format!("<p>{}{code}</p>", escape(why)),
        );
    };
    match refusal {
        Refusal::Page(why) => shown(why, None),
        Refusal::Redirect { verified: true, .. } => match refusal_location(base, refusal) {
            Some(location) => send_redirect(&location),
            None => shown("the request cannot be answered", None),
        },
        Refusal::Redirect { description, error, .. } => shown(description, Some(error)),
    }
}

/// `text` in the user's language, as `/ReAuth` answers its errors.
fn localized(text: &str) -> String {
    moqui_core::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

fn url_encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// `decide#Authorize` (`POST /oauth/mcp/authorizeConfirm`, with the session's token): the user's answer. Allow, after
/// a recent sign-in (or the password and code given here), makes a grant with a single-use code and sends the browser
/// to the client with it; Deny sends `access_denied`; Sign out keeps the request and goes through the sign-in again.
fn decide_authorize(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(factory) = factory().filter(|factory| enabled(factory)) else {
        send_page(404, "Not found", "<p>OAuth is off on this server.</p>");
        return Ok(BTreeMap::new());
    };
    let params = AuthorizeParams::from_parameters(parameters);
    let Some(user_id) = signed_in_user() else {
        send_page(
            401,
            "Signed out",
            "<p>You are no longer signed in. Start again from the app you are connecting.</p>",
        );
        return Ok(BTreeMap::new());
    };
    let text = |name: &str| parameters.get(name).map(to_plain_string).unwrap_or_default();
    let decision = text("decision");
    if decision == "signOut" {
        moqui_core::user::logout().map_err(Error::from)?;
        sign_in_first(&params);
        return Ok(BTreeMap::new());
    }
    // the permissions first: nothing of a client is checked or fetched for one who may not connect
    if !may_connect() {
        not_allowed();
        return Ok(BTreeMap::new());
    }
    let base = request_base(&factory);
    let settings = Settings::of(&factory);
    let checked = match check_authorize(facade, &base, &params, &settings) {
        Ok(checked) => checked,
        Err(refusal) => {
            refuse(&base, &refusal);
            return Ok(BTreeMap::new());
        }
    };
    let access = if text("access") == READ_ONLY { READ_ONLY } else { ASK };
    // a code for the confirmation, sent to a factor the page offered, or mailed to an account with no password
    let factor = text("sendFactor");
    if !factor.is_empty() || decision == "sendEmailCode" {
        let sent = if factor.is_empty() {
            moqui_core::user::send_reauth_email_code()
        } else {
            moqui_core::user::send_reauth_code(&factor)
        };
        let note = match sent {
            Ok(()) => localized("A code was sent: enter it below."),
            Err(error) => localized(error.message()),
        };
        // the Send buttons stay while the password checked holds, for another factor or another try
        let sendable = moqui_core::user::reauth_sendable_factors().unwrap_or_else(|error| {
            tracing::warn!("the factors a code can be sent to could not be read: {error}");
            Vec::new()
        });
        return consent_page(
            &checked,
            &settings,
            Some(&Reauth::asking(Some(note), true, sendable)),
            access,
        );
    }
    if decision != "approve" {
        // the user's own answer on a page that named where it goes: sent back for any client, so it stops waiting
        let refusal = Refusal::Redirect {
            redirect_uri: checked.redirect_uri.clone(),
            error: "access_denied",
            description: "the user denied the request".to_string(),
            state: checked.params.state.clone(),
            verified: true,
        };
        refuse(&base, &refusal);
        return Ok(BTreeMap::new());
    }
    // a lasting credential needs a recent sign-in, so a session taken over long after it signed in cannot make one
    if !moqui_core::user::recent_auth(RECENT_AUTH_MILLIS) {
        let (password, code) = (text("password"), text("code"));
        if password.is_empty() && code.trim().is_empty() {
            let reauth = Reauth::asking(Some(localized("Confirm it is you first.")), false, Vec::new());
            return consent_page(&checked, &settings, Some(&reauth), access);
        }
        match moqui_core::user::reauthenticate(&password, code.trim()) {
            Ok(moqui_core::user::CodeLogin::LoggedIn) => {}
            Ok(moqui_core::user::CodeLogin::CodeNeeded { text, sendable }) => {
                let reauth = Reauth::asking(Some(text), true, sendable);
                return consent_page(&checked, &settings, Some(&reauth), access);
            }
            Err(error) => {
                let reauth = Reauth::asking(Some(localized(error.message())), false, Vec::new());
                return consent_page(&checked, &settings, Some(&reauth), access);
            }
        }
    }
    let code = issue_code(facade, &user_id, &checked, access, settings.code_seconds)?;
    send_redirect(&with_query(
        &checked.redirect_uri,
        &[("code", &code), ("state", &checked.params.state), ("iss", &base)],
    ));
    Ok(BTreeMap::new())
}

/// Make the grant of a consent with its single-use code, good for `code_seconds`; the code, which only its hash keeps.
///
/// # Errors
///
/// When the grant cannot be written.
pub fn issue_code(
    facade: &EntityFacade,
    user_id: &str,
    checked: &Authorize,
    access: &str,
    code_seconds: i64,
) -> Result<String, Error> {
    let _authz = authz_off();
    let client_row = client_row(facade, &checked.client)?
        .ok_or_else(|| Error::new(format!("the client {} has no row", checked.client.client_id)))?;
    let code = moqui_core::user::random_string(43)?;
    let at = now();
    let mut grant = facade.make_value(GRANT)?;
    // random, as each refresh token begins with it: only a holder of one of the grant's tokens can name it
    grant.set("mcpOAuthGrantId", Value::string(new_id()?));
    grant.set(
        "mcpOAuthClientId",
        client_row.get("mcpOAuthClientId").cloned().unwrap_or(Value::Null),
    );
    grant.set("userId", Value::string(user_id));
    grant.set("accessLevelEnumId", Value::string(access));
    grant.set("scopeText", Value::string(SCOPE));
    grant.set("codeHash", Value::string(moqui_core::user::single_use_hash(&code)?));
    grant.set("codeChallenge", Value::string(&checked.params.code_challenge));
    grant.set("redirectUri", Value::string(&checked.redirect_uri));
    if !checked.params.resource.is_empty() {
        grant.set("resource", Value::string(&checked.params.resource));
    }
    if !checked.params.dpop_jkt.is_empty() {
        grant.set("dpopThumbprint", Value::string(&checked.params.dpop_jkt));
    }
    grant.set("codeExpireDate", stamp(at + code_seconds * 1000));
    grant.set("approvedDate", stamp(at));
    facade
        .transactions_for(GRANT)?
        .run(TransactionAttribute::ForceNew, None, || grant.create(facade))?;
    Ok(code)
}

/// The row of a client: a registered one by its id, a metadata document one by its URL's hash.
fn client_row(facade: &EntityFacade, client: &Client) -> Result<Option<EntityValue>, Error> {
    if client.cimd {
        return facade
            .find(CLIENT)?
            .eq("clientKeyHash", Value::string(client_key_hash(&client.client_id, true)))
            .one();
    }
    facade
        .find(CLIENT)?
        .eq("mcpOAuthClientId", Value::string(&client.client_id))
        .one()
}
