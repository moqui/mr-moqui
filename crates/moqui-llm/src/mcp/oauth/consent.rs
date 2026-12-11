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

use super::clients::uri_host;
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
}

const PARAM_NAMES: [&str; 8] = [
    "response_type",
    "client_id",
    "redirect_uri",
    "code_challenge",
    "code_challenge_method",
    "state",
    "resource",
    "scope",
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
        }
    }

    fn values(&self) -> [&str; 8] {
        [
            &self.response_type,
            &self.client_id,
            &self.redirect_uri,
            &self.code_challenge,
            &self.code_challenge_method,
            &self.state,
            &self.resource,
            &self.scope,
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
    /// Sent back to the client's redirect URI with `error` and the request's `state`.
    Redirect {
        redirect_uri: String,
        error: &'static str,
        description: String,
        state: String,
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
        ("Content-Security-Policy", "frame-ancestors 'none'"),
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

/// `show#Authorize` (`GET /oauth/mcp/authorize`): check the request, sign the browser in when it is not (the request
/// kept in the session meanwhile), and ask the user to let the client in.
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
    let base = request_base(&factory);
    let settings = Settings::of(&factory);
    let checked = match check_authorize(facade, &base, &params, &settings) {
        Ok(checked) => checked,
        Err(refusal) => {
            moqui_core::user::session::set_session_attribute(PENDING, None);
            refuse(&base, &refusal);
            return Ok(BTreeMap::new());
        }
    };
    let signed_in = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .is_some_and(|id| !id.is_empty());
    if !signed_in {
        // the ordinary sign-in (its second factor and identity providers), then back here with the request kept
        moqui_core::user::session::set_session_attribute(PENDING, Some(&params.to_json().to_string()));
        send_redirect(&format!("/Login?returnTo={}", url_encode(AUTHORIZE_PATH)));
        return Ok(BTreeMap::new());
    }
    moqui_core::user::session::set_session_attribute(PENDING, None);
    if !moqui_core::user::has_permission("McpServerUse").unwrap_or(false) {
        send_page(
            403,
            "Not allowed",
            "<p>Your account may not connect MCP clients: it needs the McpServerUse permission (the AGENT_MCP_USERS \
             group). Ask an administrator.</p>",
        );
        return Ok(BTreeMap::new());
    }
    let username = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
    let token = moqui_core::user::csrf_token().map_err(Error::from)?;
    let client = &checked.client;
    let redirect_host = uri_host(&checked.redirect_uri)
        .map(|(_, host)| host)
        .unwrap_or_default();
    let who = if client.cimd {
        let host = uri_host(&client.client_id).map(|(_, host)| host).unwrap_or_default();
        format!(
            "<strong>{}</strong>, described by <strong>{}</strong>",
            escape(&client.display_name()),
            escape(&host)
        )
    } else {
        format!(
            "<strong>{}</strong> (the name it gave when it registered; not verified)",
            escape(&client.display_name())
        )
    };
    let body = format!(
        "<p>{who} wants to use the tools of this Moqui server as <strong>{}</strong>, with your permissions.</p>\
         <p>After you decide, your browser goes back to <strong>{}</strong>. Continue only if you started this from \
         that app.</p>\
         <form method=\"post\" action=\"{CONFIRM_PATH}\">{}\
         <input type=\"hidden\" name=\"moquiSessionToken\" value=\"{}\">\
         <fieldset style=\"border:1px solid #ccc;padding:.6em 1em\"><legend>Access</legend>\
         <p><label><input type=\"radio\" name=\"access\" value=\"{ASK}\" checked> Ask before changes: it reads what \
         you can read; each change waits for your approval in Moqui</label></p>\
         <p><label><input type=\"radio\" name=\"access\" value=\"{READ_ONLY}\"> Read only: no tool that may change \
         anything</label></p></fieldset>\
         <p>The connection lasts up to {} days; you can end it any time in your account's devices.</p>\
         <p><button type=\"submit\" name=\"decision\" value=\"approve\">Allow</button> \
         <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button></p></form>",
        escape(&username),
        escape(&redirect_host),
        checked.params.hidden_fields(),
        escape(&token),
        settings.refresh_days,
    );
    send_page(200, "Connect an MCP client", &body);
    Ok(BTreeMap::new())
}

/// Show a refusal on the page, or send it back to the client.
fn refuse(base: &str, refusal: &Refusal) {
    match (refusal, refusal_location(base, refusal)) {
        (Refusal::Page(why), _) => send_page(
            400,
            "This connection cannot be made",
            &format!("<p>{}</p>", escape(why)),
        ),
        (_, Some(location)) => send_redirect(&location),
        (Refusal::Redirect { description, .. }, None) => send_page(
            400,
            "This connection cannot be made",
            &format!("<p>{}</p>", escape(description)),
        ),
    }
}

fn url_encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// `decide#Authorize` (`POST /oauth/mcp/authorizeConfirm`, with the session's token): the user's answer. Allow makes a
/// grant with a single-use code and sends the browser to the client with it; Deny sends `access_denied`.
fn decide_authorize(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(factory) = factory().filter(|factory| enabled(factory)) else {
        send_page(404, "Not found", "<p>OAuth is off on this server.</p>");
        return Ok(BTreeMap::new());
    };
    let params = AuthorizeParams::from_parameters(parameters);
    let Some(user_id) = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
    else {
        send_page(
            401,
            "Signed out",
            "<p>You are no longer signed in. Start again from the app you are connecting.</p>",
        );
        return Ok(BTreeMap::new());
    };
    let base = request_base(&factory);
    let settings = Settings::of(&factory);
    let checked = match check_authorize(facade, &base, &params, &settings) {
        Ok(checked) => checked,
        Err(refusal) => {
            refuse(&base, &refusal);
            return Ok(BTreeMap::new());
        }
    };
    let decision = parameters.get("decision").map(to_plain_string).unwrap_or_default();
    let permitted = moqui_core::user::has_permission("McpServerUse").unwrap_or(false);
    if decision != "approve" || !permitted {
        let description = if permitted {
            "the user denied the request"
        } else {
            "the user may not connect MCP clients"
        };
        let refusal = Refusal::Redirect {
            redirect_uri: checked.redirect_uri.clone(),
            error: "access_denied",
            description: description.to_string(),
            state: checked.params.state.clone(),
        };
        refuse(&base, &refusal);
        return Ok(BTreeMap::new());
    }
    let access = match parameters.get("access").map(to_plain_string).as_deref() {
        Some(READ_ONLY) => READ_ONLY,
        _ => ASK,
    };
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
    grant.set_sequenced_id_primary(facade)?;
    grant.set("clientId", client_row.get("clientId").cloned().unwrap_or(Value::Null));
    grant.set("userId", Value::string(user_id));
    grant.set("accessLevelEnumId", Value::string(access));
    grant.set("scopeText", Value::string(SCOPE));
    grant.set("codeHash", Value::string(moqui_core::user::single_use_hash(&code)?));
    grant.set("codeChallenge", Value::string(&checked.params.code_challenge));
    grant.set("redirectUri", Value::string(&checked.redirect_uri));
    if !checked.params.resource.is_empty() {
        grant.set("resource", Value::string(&checked.params.resource));
    }
    grant.set("codeExpireDate", stamp(at + code_seconds * 1000));
    grant.set("approvedDate", stamp(at));
    facade
        .transactions_for(GRANT)?
        .run(TransactionAttribute::ForceNew, None, || grant.create(facade))?;
    Ok(code)
}

/// The row of a client: a registered one by its id, a metadata document one by its URL.
fn client_row(facade: &EntityFacade, client: &Client) -> Result<Option<EntityValue>, Error> {
    let field = if client.cimd { "clientIdUrl" } else { "clientId" };
    facade.find(CLIENT)?.eq(field, Value::string(&client.client_id)).one()
}
