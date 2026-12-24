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

//! `org.moqui.sso.AuthServices`: `login#User`, `handle#Callback`, and `logout#User`, from the `moqui-sso` component's
//! `AuthenticationFlow` and `MoquiSecurityGrantedAccessAdapter`, on the host's [`crate::sso::SsoClient`].
//!
//! The account sync is Java's: the `AuthFlowFieldMap` rules map the profile attributes (an expression, or a mapping
//! service), the `UserAccount` is updated through `update#UserAccount` or created, and `UserGroupMember` follows
//! `AuthFlowRoleMap`: a mapped role adds its group, and a current group no mapped role names is ended unless it is the
//! flow's `defaultUserGroupId`. The default group is given once: by the sign-in that makes the account or first links it,
//! when no mapped role gave a group. A later sign-in with no active membership gives none, so an account whose
//! memberships were ended has no groups until somebody gives it one. Unlike Java, the account is first the one whose
//! `externalUserId` is the provider's id, and only then the one with the profile's username; an account linked to a
//! different provider id is refused. The sync runs in its own transaction, so a failure part way changes nothing. The
//! login replaces the session id. A failure is logged and the browser goes back to `/Login`, as in Java.
//!
//! Bounded delegation (mr-boss plan/design-admin.md §1.1, §6; impl-admin P10), which a sign-in obeys whoever wrote the
//! flow's rows. The membership rules still apply when sync disables artifact authorization.
//! - an existing account that no provider id is linked to is linked only by the flow's rule
//!   (`AuthFlow.accountLinkEnumId`): `AflVerifiedEmail`, the provider's verified email address equal to the
//!   account's; any other value, or none, links no existing account. An account in a privileged group, or in a group
//!   that grants a sealed permission, is never linked by a sign-in: an administrator links it (`externalUserId`).
//! - a provider's id is linked with the provider it is of (`UserAccount.externalAuthFlowId`, which the sign-in sets):
//!   an id is unique at its provider only, so an account another provider is named on is never signed in by this one,
//!   whatever id it asserts ([`linked_account`]). An account with an id and no provider named (linked by hand, or
//!   before providers were told apart) is taken by the provider that first signs in with the id; with several providers
//!   enabled, never an account in a privileged group or in a group granting a sealed permission
//!   ([`unscoped_link_allowed`]).
//! - a closed account (disabled for good, or ended) is refused before anything is written.
//! - under the same `AflVerifiedEmail` rule, a sign-in whose verified email is the account's address records it
//!   (`moqui.security.public.VerifiedAddress`, [`note_verified_address`]), as the registration's mail link does.
//! - a role map or a default group never gives a membership in a privileged group or in a group that grants a sealed
//!   permission ([`sso_may_give`]); such a row is logged and passed over.
//! - the sync ends only memberships in the groups the flow's role maps name, and never one a sign-in may not give, so
//!   an administrator's membership, and what an access administrator gave by hand, stay.
//!
//! `check#Flow` is the explicit test of a flow's configuration (`org.moqui.admin.ConfigurationServices
//! test#IdentityProvider`): the same start a login makes, with nothing kept and nobody redirected.

use std::collections::{BTreeMap, BTreeSet};

use super::util::param_text;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, EntityValue};
use crate::service::call::{sync_with, CallOptions};
use crate::sso::{FlowConfig, FlowKind, OauthConfig, OidcConfig, SsoProfile};
use crate::transaction::TransactionAttribute;
use crate::user::session::{session_attribute, set_session_attribute};

const ACCOUNT: &str = "moqui.security.UserAccount";

const PENDING: &str = "moquiAuthFlowPending";
/// The session attribute of the button on the page that asks first ([`asked_first`]): what it sends in `asked`.
const ASKED: &str = "moquiAuthFlowAsked";
const RETURN_TO: &str = "moquiAuthFlowReturnTo";
const EXTERNAL_LOGOUT: &str = "moquiAuthFlowExternalLogout";
const FLOW_ID: &str = "moquiAuthFlowId";
const ID_TOKEN: &str = "moquiAuthFlowIdToken";

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, login_user)?;
    rust_service!(map, handle_callback)?;
    rust_service!(map, logout_user)?;
    rust_service!(map, check_flow)?;
    Ok(())
}

fn login_user(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let ask = matches!(param_text(parameters, "askFirst").as_str(), "true" | "Y");
    if ask && asked_first(parameters, facade, "/sso/login", &["authFlowId", "returnTo"]) {
        return Ok(BTreeMap::new());
    }
    // a browser's own login is no app's sign-in (sso_app.rs)
    set_session_attribute(super::sso_app::PENDING_APP, None);
    finish("org.moqui.sso.AuthServices.login#User", login(parameters, facade))
}

/// Whether this start was answered with a page that asks the user first (ASVS 7.6.2): one that another site made the
/// browser send, or may have: over plain http a browser says nothing of it when that site suppresses the `Referer`. A
/// provider the user is signed in at may answer with no question, so it would sign them in here with nothing they did.
/// The page's button sends the start again, with `fields` of its parameters to `path` and, in `asked`, what this session
/// alone knows. A flow that is not there is left to the start, which refuses it.
pub(super) fn asked_first(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
    path: &str,
    fields: &[&str],
) -> bool {
    let clicked = param_text(parameters, "asked");
    if !clicked.is_empty() && session_attribute(ASKED).as_deref() == Some(clicked.as_str()) {
        set_session_attribute(ASKED, None);
        return false;
    }
    if !crate::web::current_request().is_some_and(|request| crate::web::may_be_another_sites(&request)) {
        return false;
    }
    let Ok((flow, _)) = load_flow(facade, &param_text(parameters, "authFlowId")) else {
        return false;
    };
    // with none the page asks again: it never lets a start through
    let asked = crate::user::random_string(32).unwrap_or_default();
    let mut fields: Vec<(&str, String)> = fields
        .iter()
        .map(|name| (*name, param_text(parameters, name)))
        .filter(|(_, value)| !value.is_empty())
        .collect();
    set_session_attribute(ASKED, Some(&asked));
    fields.push(("asked", asked));
    super::sso_app::send_ask_page(&field(&flow, "description"), path, &fields);
    true
}

/// `login#User` for an app's sign-in (`sso_app.rs`), which has checked and kept its own part first.
pub(super) fn login_user_for_app(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    finish("org.moqui.sso.AuthServices.start#AppLogin", login(parameters, facade))
}

fn handle_callback(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    finish(
        "org.moqui.sso.AuthServices.handle#Callback",
        callback(parameters, facade),
    )
}

fn logout_user(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let outcome = logout(parameters, facade);
    if let (Err(err), true) = (&outcome, asks_for_json()) {
        tracing::error!("SSO org.moqui.sso.AuthServices.logout#User failed: {}", err.message());
        crate::web::send_json_error(500, "The sign-out failed");
        return Ok(BTreeMap::new());
    }
    finish("org.moqui.sso.AuthServices.logout#User", outcome)
}

/// Whether the request asks for a JSON answer, as the shell's sign-out does.
fn asks_for_json() -> bool {
    crate::web::current_request().is_some_and(|request| {
        request
            .header("accept")
            .is_some_and(|accept| accept.contains("application/json"))
    })
}

/// A failed login, callback, or logout is logged and the browser goes back to `/Login`, or for an app's sign-in to the
/// app with the error (`sso_app.rs`). The call still returns.
fn finish(name: &str, outcome: Result<(), LibError>) -> Result<BTreeMap<String, Value>, LibError> {
    if let Err(err) = outcome {
        tracing::error!("SSO {name} failed: {}", err.message());
        if !super::sso_app::failed_to_app("server_error") {
            crate::web::send_redirect(&format!("{}/Login", base()));
        }
    }
    Ok(BTreeMap::new())
}

/// The absolute root of this server, for the callback URL the provider redirects to: the render's base URL when it is
/// absolute, else the scheme and host of the request, else the conf `webroot` URL.
fn base() -> String {
    let base = crate::web::base_url();
    if base.contains("://") {
        return base.trim_end_matches('/').to_string();
    }
    if let Some(url) = crate::web::request_url() {
        if let Some((scheme, rest)) = url.split_once("://") {
            let host = rest.split('/').next().unwrap_or("");
            return format!("{scheme}://{host}");
        }
    }
    ExecutionContext::with_current(|ctx| ctx.factory().webapp_root_url("webroot"))
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_string()
}

/// The address the provider of a flow sends the browser back to, registered there: one for each provider, so an answer
/// says which one it is of ([`callback`]).
fn callback_uri(auth_flow_id: &str) -> String {
    format!(
        "{}/sso/callback/{}",
        base(),
        crate::screen::encode_path_name(auth_flow_id)
    )
}

fn field(row: &EntityValue, name: &str) -> String {
    row.get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

/// The same-origin `returnTo`, or none.
fn safe_return_to(url: &str) -> Option<String> {
    (!url.is_empty() && crate::web::is_same_origin_redirect(url, None)).then(|| url.to_string())
}

fn find_one(facade: &EntityFacade, entity: &str, id: &str) -> Result<Option<EntityValue>, LibError> {
    if id.is_empty() {
        return Ok(None);
    }
    facade
        .find(entity)?
        .disable_authz()
        .eq("authFlowId", Value::string(id))
        .one()
}

/// The flow and its protocol row. A disabled or inbound flow is not a login.
fn load_flow(facade: &EntityFacade, auth_flow_id: &str) -> Result<(EntityValue, FlowConfig), LibError> {
    load_flow_as(facade, auth_flow_id, false)
}

/// [`load_flow`]; with `for_check` a disabled flow is read too, for the test of its configuration (`check#Flow`).
fn load_flow_as(
    facade: &EntityFacade,
    auth_flow_id: &str,
    for_check: bool,
) -> Result<(EntityValue, FlowConfig), LibError> {
    let flow = find_one(facade, "moqui.security.sso.AuthFlow", auth_flow_id)?
        .ok_or_else(|| LibError::new(format!("AuthFlow {auth_flow_id} not found")))?;
    if (field(&flow, "disabled") == "Y" && !for_check) || field(&flow, "inbound") == "Y" {
        return Err(LibError::new(format!(
            "AuthFlow {auth_flow_id} is not available for login"
        )));
    }
    let kind = match field(&flow, "authFlowTypeEnumId").as_str() {
        "AftOidc" => {
            let row = find_one(facade, "moqui.security.sso.OidcFlow", auth_flow_id)?
                .ok_or_else(|| LibError::new(format!("AuthFlow {auth_flow_id} has no OidcFlow")))?;
            let algorithm_id = field(&row, "preferredJwsAlgorithmEnumId");
            let preferred_jws_algorithm = if algorithm_id.is_empty() {
                String::new()
            } else {
                facade
                    .find("moqui.basic.Enumeration")?
                    .disable_authz()
                    .eq("enumId", Value::string(&algorithm_id))
                    .one()?
                    .map(|row| field(&row, "optionValue"))
                    .unwrap_or_default()
            };
            FlowKind::Oidc(OidcConfig {
                client_type: field(&row, "clientTypeEnumId"),
                client_id: field(&row, "clientId"),
                secret: row.secret_text("secret")?.unwrap_or_default(),
                discovery_uri: field(&row, "discoveryUri"),
                issuer: field(&row, "issuer"),
                realm: field(&row, "realm"),
                base_uri: field(&row, "baseUri"),
                preferred_jws_algorithm,
                use_nonce: field(&row, "useNonce") == "Y",
                required_acr: field(&row, "requiredAcr"),
                required_amr: field(&row, "requiredAmr"),
                max_sign_in_minutes: field(&row, "maxSignInMinutes").parse().ok(),
                apple_team_id: field(&row, "appleTeamId"),
                apple_key_id: field(&row, "appleKeyId"),
            })
        }
        "AftOauth" => {
            let row = find_one(facade, "moqui.security.sso.OauthFlow", auth_flow_id)?
                .ok_or_else(|| LibError::new(format!("AuthFlow {auth_flow_id} has no OauthFlow")))?;
            FlowKind::Oauth(OauthConfig {
                client_type: field(&row, "clientTypeEnumId"),
                client_id: field(&row, "clientId"),
                secret: row.secret_text("secret")?.unwrap_or_default(),
                authorize_url: field(&row, "authorizeUrl"),
                token_url: field(&row, "tokenUrl"),
                user_info_url: field(&row, "userInfoUrl"),
                scope: field(&row, "scope"),
                reauth_prompts: field(&row, "reauthPrompts") == "Y",
            })
        }
        "AftSaml" => {
            return Err(LibError::new(format!(
                "AuthFlow {auth_flow_id} is SAML, which is not available in this port"
            )))
        }
        other => {
            return Err(LibError::new(format!(
                "AuthFlow {auth_flow_id} has unknown type {other}"
            )))
        }
    };
    let deny_internal = crate::outbound::deny_private_network(&field(&flow, "allowPrivateNetwork"));
    Ok((
        flow,
        FlowConfig {
            auth_flow_id: auth_flow_id.to_string(),
            kind,
            deny_internal,
        },
    ))
}

/// The permissions one of which `check#Flow` needs: who configures connections, or who administers access.
const CHECK_PERMISSIONS: [&str; 2] = ["ADMIN_CONNECTION_MANAGE", "ADMIN_ACCESS_MANAGE"];

/// `check#Flow`: whether a login through the flow could start as it is configured now, enabled or not: its protocol row
/// is complete, an OpenID provider's discovery document is read and is one, the endpoints are URLs and the client is
/// built, exactly as `login#User` starts a login. Nothing is kept in the session, nobody is redirected, no account is
/// made and no token is asked for, so the client secret is not proven: only a sign-in does that. Out: `passed`,
/// `message` (why not; the host's own text, which names URLs and never the secret), `authorizeHost`, the host the
/// browser would be sent to, and `callbackUrl`, the redirect URI to register at the provider. An error without one of
/// [`CHECK_PERMISSIONS`].
fn check_flow(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let permitted = CHECK_PERMISSIONS
        .iter()
        .any(|permission| crate::user::has_permission(permission).unwrap_or(false));
    if !permitted {
        return Err(LibError::new(format!(
            "{} or {} is required",
            CHECK_PERMISSIONS[0], CHECK_PERMISSIONS[1]
        )));
    }
    let auth_flow_id = param_text(parameters, "authFlowId");
    let redirect_uri = callback_uri(&auth_flow_id);
    let started = load_flow_as(facade, &auth_flow_id, true)
        .and_then(|(_, flow)| crate::sso::client()?.start(&flow, &redirect_uri));
    let mut out = BTreeMap::new();
    out.insert("callbackUrl".to_string(), Value::string(&redirect_uri));
    match started {
        Ok(started) => {
            let host = started
                .authorize_url
                .split_once("://")
                .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
                .unwrap_or("");
            out.insert("passed".to_string(), Value::Bool(true));
            out.insert("authorizeHost".to_string(), Value::string(host));
        }
        Err(err) => {
            out.insert("passed".to_string(), Value::Bool(false));
            out.insert("message".to_string(), Value::string(err.message()));
        }
    }
    Ok(out)
}

/// `login#User`: keep a same-origin `returnTo`, start the flow, keep its state in the session, and redirect.
fn login(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Result<(), LibError> {
    let auth_flow_id = param_text(parameters, "authFlowId");
    let (_, flow) = load_flow(facade, &auth_flow_id)?;
    // Without a returnTo the one an earlier, unfinished login stored is cleared; Java keeps it for this login.
    match safe_return_to(&param_text(parameters, "returnTo")) {
        Some(url) => set_session_attribute(RETURN_TO, Some(&url)),
        None => set_session_attribute(RETURN_TO, None),
    }
    let redirect_uri = callback_uri(&auth_flow_id);
    let started = crate::sso::client()?.start(&flow, &redirect_uri)?;
    // A re-authentication (check#RecentAuth) asks an OpenID provider to sign the user in again rather than answer from
    // its own session (OIDC `prompt=login`, and `max_age=0`, with which the ID token must carry `auth_time`); the
    // callback checks that `auth_time` is after this request, so a provider that ignores it gives no recent sign-in.
    let reauth = matches!(param_text(parameters, "reauth").as_str(), "true" | "Y");
    let pending = serde_json::json!({ "authFlowId": auth_flow_id, "pending": started.pending, "reauth": reauth,
        "startedAt": crate::user::now_millis() });
    set_session_attribute(PENDING, Some(&pending.to_string()));
    let mut authorize_url = started.authorize_url;
    if let FlowKind::Oidc(config) = &flow.kind {
        for (name, value) in asked_of_provider(config, reauth) {
            let separator = if authorize_url.contains('?') { '&' } else { '?' };
            authorize_url = format!("{authorize_url}{separator}{name}={}", super::sso_app::percent(&value));
        }
    }
    crate::web::send_redirect(&authorize_url);
    Ok(())
}

/// What the authorization request asks an OpenID provider about the user's sign-in there: a new one for a
/// re-authentication, else one no older than the flow allows, and of the strength it requires. What it answers is checked
/// all the same ([`check_assurance`]).
fn asked_of_provider(config: &crate::sso::OidcConfig, reauth: bool) -> Vec<(&'static str, String)> {
    let mut asked = Vec::new();
    if reauth {
        asked.push(("prompt", "login".to_string()));
        asked.push(("max_age", "0".to_string()));
    } else if let Some(minutes) = config.max_sign_in_minutes {
        asked.push(("max_age", minutes.saturating_mul(60).to_string()));
    }
    let acr = config.required_acr.split_whitespace().collect::<Vec<_>>().join(" ");
    if !acr.is_empty() {
        asked.push(("acr_values", acr));
    }
    asked
}

/// Refuse a sign-in the provider did not make as the flow requires (ASVS 6.8.4): the ID token's `acr` not one of
/// `requiredAcr`, its `amr` with none of `requiredAmr`, or its `auth_time` older than `maxSignInMinutes`. A claim that is
/// required and missing is a refusal. OAuth has no such claims, and its flows no such settings.
fn check_assurance(flow: &FlowConfig, profile: &SsoProfile, now: i64) -> Result<(), LibError> {
    let FlowKind::Oidc(config) = &flow.kind else {
        return Ok(());
    };
    let refuse = |what: String| Err(LibError::new(format!("AuthFlow {}: {what}", flow.auth_flow_id)));
    let given = |name: &str| -> Vec<String> {
        match profile.attributes.get(name) {
            Some(Value::List(values)) => values.iter().map(to_plain_string).collect(),
            Some(value) if !is_empty(value) => vec![to_plain_string(value)],
            _ => Vec::new(),
        }
    };
    for (claim, required) in [("acr", &config.required_acr), ("amr", &config.required_amr)] {
        let values = given(claim);
        if !required.trim().is_empty()
            && !required
                .split_whitespace()
                .any(|one| values.iter().any(|value| value == one))
        {
            return refuse(format!(
                "the provider signed the user in with {claim} {}, and one of {required} is required",
                if values.is_empty() {
                    "none".to_string()
                } else {
                    values.join(" ")
                }
            ));
        }
    }
    if let Some(minutes) = config.max_sign_in_minutes {
        let Some(at) = auth_time(profile) else {
            return refuse("the provider did not say when the user signed in (no auth_time)".to_string());
        };
        if now - at > minutes.saturating_mul(60_000).saturating_add(AUTH_TIME_SKEW_MILLIS) {
            return refuse(format!(
                "the user signed in at the provider more than {minutes} minutes ago"
            ));
        }
    }
    Ok(())
}

/// `handle#Callback`: complete the flow the session started, sync the account, log in.
///
/// The session says which provider the browser was sent to, and the address the answer came to whose it is
/// (`authFlowId`, [`callback_uri`]). An answer at another provider's address is refused before its code goes anywhere:
/// a provider that sent the browser on to another one would else be given that one's code (ASVS 10.2.2).
fn callback(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Result<(), LibError> {
    let stored = session_attribute(PENDING).ok_or_else(|| LibError::new("no SSO login is in progress"))?;
    // One callback per login: the state cannot be replayed.
    set_session_attribute(PENDING, None);
    let stored: serde_json::Value =
        serde_json::from_str(&stored).map_err(|err| LibError::new(format!("SSO state is not readable: {err}")))?;
    let auth_flow_id = stored
        .get("authFlowId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let pending = stored
        .get("pending")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let answered = param_text(parameters, "authFlowId");
    if answered != auth_flow_id {
        return Err(LibError::new(format!(
            "the browser was sent to the provider of AuthFlow {auth_flow_id} and came back at the address of another one \
             ({}): register {} at the provider",
            if answered.is_empty() { "none" } else { &answered },
            callback_uri(&auth_flow_id)
        )));
    }
    let (flow_row, flow) = load_flow(facade, &auth_flow_id)?;
    // The OIDC and OAuth parameters only. `RelayState`, which Java takes as the return URL ahead of the session's, is
    // SAML's (not in this port), so a return URL is never taken from the callback's query.
    let callback: BTreeMap<String, String> = crate::web::parameters()
        .into_iter()
        .filter(|(name, _)| {
            matches!(
                name.as_str(),
                "code" | "state" | "iss" | "error" | "error_description" | "error_uri"
            )
        })
        .map(|(name, value)| (name, to_plain_string(&value)))
        .collect();
    let profile = crate::sso::client()?.complete(&flow, &pending, &callback)?;
    let reauth = stored
        .get("reauth")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let started_at = stored.get("startedAt").and_then(serde_json::Value::as_i64);
    let username = sign_in(facade, &flow_row, &flow, &profile, reauth, started_at)?;
    set_session_attribute(EXTERNAL_LOGOUT, Some("true"));
    set_session_attribute(FLOW_ID, Some(&auth_flow_id));
    set_session_attribute(ID_TOKEN, profile.id_token.as_deref());
    match session_attribute(RETURN_TO).and_then(|url| safe_return_to(&url)) {
        Some(url) => {
            // an app's sign-in: done by this user, through this provider round trip (sso_app.rs)
            if url == super::sso_app::APP_CODE_PATH {
                if let Some(user_id) = crate::user::current_user_id()? {
                    super::sso_app::callback_done(&user_id);
                }
            }
            set_session_attribute(RETURN_TO, Some(&url));
        }
        None => set_session_attribute(RETURN_TO, None),
    }
    tracing::info!("SSO login of {username} through AuthFlow {auth_flow_id}");
    Ok(())
}

/// The sign-in of a completed flow: the account synced, the user logged in, and the conf's `login`
/// `sso-linked-service` told of the provider id the account now holds ([`note_linked`]). The username logged in.
fn sign_in(
    facade: &EntityFacade,
    flow_row: &EntityValue,
    flow: &FlowConfig,
    profile: &SsoProfile,
    reauth: bool,
    started_at: Option<i64>,
) -> Result<String, LibError> {
    let auth_flow_id = &flow.auth_flow_id;
    let username = profile
        .username
        .clone()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| LibError::new(format!("AuthFlow {auth_flow_id}: the provider gave no username")))?;
    check_assurance(flow, profile, crate::user::now_millis())?;
    let username = sync_account(facade, flow_row, profile, &username)?;
    let authenticated_at = sign_in_time(flow, profile, reauth, started_at, crate::user::now_millis());
    if reauth && authenticated_at.is_none() {
        tracing::warn!(
            "SSO re-authentication of {username} through AuthFlow {auth_flow_id}: the provider did not sign the user in again \
             (no auth_time after the request), so it is not a recent sign-in"
        );
    }
    crate::user::login_external_user(&username, authenticated_at).map_err(|err| LibError::new(err.message()))?;
    if let Some(user_id) = crate::user::current_user_id()?.filter(|id| !id.is_empty()) {
        note_linked(facade, flow_row, flow, profile, &user_id);
    }
    Ok(username)
}

/// The host of a URL, lower case: `None` for one with no host.
fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if host.starts_with('[') {
        host.split_inclusive(']').next().unwrap_or(host)
    } else {
        host.split(':').next().unwrap_or(host)
    };
    Some(host.to_ascii_lowercase()).filter(|host| !host.is_empty())
}

/// Tell the conf's `login` `sso-linked-service` (none by default) that a real sign-in through a provider linked or
/// confirmed the account's provider id (`UserAccount.externalUserId`), so an application can tie its own records to the
/// identity (Smithy's imported GitHub authors). In: `userId`, `authFlowId`, `providerHost` (the host of the user info
/// endpoint, else of the ID token's issuer), `externalUserId`, `login` (the provider's username when the profile has
/// one), `email` and `emailVerified` (the provider's `email_verified` claim is true), and `urlsOverridden` (the flow sets
/// an endpoint or discovery URL of its own instead of its client type's). Called once the sign-in's transaction commits
/// (at once with none), with authorization disabled; a failure is logged and never undoes or blocks the sign-in. A
/// write of `externalUserId` by hand is not a sign-in and calls nothing.
fn note_linked(facade: &EntityFacade, flow_row: &EntityValue, flow: &FlowConfig, profile: &SsoProfile, user_id: &str) {
    let service = crate::user::policy::sso_linked_service();
    if service.is_empty() || profile.id.is_empty() {
        return;
    }
    let claim = |name: &str| {
        profile
            .attributes
            .get(name)
            .filter(|value| !is_empty(value))
            .map(to_plain_string)
            .filter(|text| !text.trim().is_empty())
    };
    let provider_host = profile
        .user_info_url
        .as_deref()
        .and_then(url_host)
        .or_else(|| claim("iss").as_deref().and_then(url_host))
        .unwrap_or_default();
    let login = ["login", "preferred_username", "username"]
        .iter()
        .find_map(|name| claim(name))
        .unwrap_or_default();
    let urls_overridden = match &flow.kind {
        FlowKind::Oauth(config) => {
            !(config.authorize_url.trim().is_empty()
                && config.token_url.trim().is_empty()
                && config.user_info_url.trim().is_empty())
        }
        FlowKind::Oidc(config) => !(config.discovery_uri.trim().is_empty() && config.base_uri.trim().is_empty()),
    };
    let mut parameters: BTreeMap<String, Value> = BTreeMap::new();
    for (name, value) in [
        ("userId", Value::string(user_id)),
        ("authFlowId", Value::string(field(flow_row, "authFlowId"))),
        ("providerHost", Value::string(provider_host)),
        ("externalUserId", Value::string(&profile.id)),
        ("login", Value::string(login)),
        ("email", Value::string(claim("email").unwrap_or_default())),
        (
            "emailVerified",
            Value::Bool(claim("email_verified").as_deref() == Some("true")),
        ),
        ("urlsOverridden", Value::Bool(urls_overridden)),
    ] {
        parameters.insert(name.to_string(), value);
    }
    let run = move || {
        let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
        let options = CallOptions {
            disable_authz: true,
            ..CallOptions::default()
        };
        let outcome = sync_with(&service, &parameters, &options);
        let errors = mark
            .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
            .unwrap_or_default();
        let user = parameters.get("userId").map(to_plain_string).unwrap_or_default();
        match outcome {
            Err(err) => tracing::error!("sso-linked-service {service} failed for {user}: {}", err.message()),
            Ok(_) if !errors.is_empty() => {
                tracing::error!("sso-linked-service {service} failed for {user}: {}", errors.join("; "));
            }
            Ok(_) => {}
        }
    };
    let tx = facade
        .transactions_for(ACCOUNT)
        .ok()
        .filter(crate::transaction::TransactionManager::in_transaction);
    match tx {
        Some(tx) => {
            if let Err(err) = tx.on_commit(run) {
                tracing::error!("sso-linked-service not scheduled after the sign-in of {user_id}: {err}");
            }
        }
        None => run(),
    }
}

/// The ID token's `auth_time` in milliseconds.
fn auth_time(profile: &SsoProfile) -> Option<i64> {
    let seconds = profile
        .attributes
        .get("auth_time")
        .map(to_plain_string)
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)?;
    #[allow(clippy::cast_possible_truncation)]
    Some((seconds * 1000.0) as i64)
}

/// How long before the login request an ID token's `auth_time` may be and still answer a re-authentication (clock skew
/// between the provider and this server).
const AUTH_TIME_SKEW_MILLIS: i64 = 60_000;

/// When the provider says the user signed in, for the recent sign-in check (`check#RecentAuth`), or none when it does not
/// prove one:
/// - OpenID Connect: the ID token's `auth_time` (seconds), never after `now`; none without it, and for a re-authentication
///   (`reauth`, which asked `prompt=login` and `max_age=0`) none unless it is after the request (`started_at`, less
///   [`AUTH_TIME_SKEW_MILLIS`]), so a provider that answered from its own session does not count.
/// - OAuth, which has no `auth_time` or `prompt`: now for a re-authentication through a flow whose row says its
///   provider asks the user to sign in every time (`OauthFlow.reauthPrompts`); none otherwise, since a provider that
///   answers from its own session would make the sign-in recent with nothing typed (SEC-WEB-84).
fn sign_in_time(
    flow: &FlowConfig,
    profile: &SsoProfile,
    reauth: bool,
    started_at: Option<i64>,
    now: i64,
) -> Option<i64> {
    match &flow.kind {
        FlowKind::Oauth(config) => (reauth && config.reauth_prompts).then_some(now),
        FlowKind::Oidc(_) => {
            let at = auth_time(profile)?.min(now);
            if reauth && started_at.is_none_or(|started| at < started - AUTH_TIME_SKEW_MILLIS) {
                return None;
            }
            Some(at)
        }
    }
}

/// `logout#User`: end the local login, then send the browser to the provider's end-session URL when it has one,
/// else to a same-origin `returnTo` or `/Login`. The local login ends even when the provider's URL cannot be had,
/// where Java leaves the user logged in when its pac4j logout throws. A request for JSON is answered with that address
/// as `redirectUrl`: the page that asked learns that the session ended, and goes there itself.
fn logout(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Result<(), LibError> {
    let base = base();
    let after = safe_return_to(&param_text(parameters, "returnTo")).unwrap_or_else(|| format!("{base}/Login"));
    let after = if after.starts_with('/') {
        format!("{base}{after}")
    } else {
        after
    };
    let auth_flow_id = session_attribute(FLOW_ID).unwrap_or_default();
    let id_token = session_attribute(ID_TOKEN);
    let provider_url = if auth_flow_id.is_empty() {
        None
    } else {
        let url = load_flow(facade, &auth_flow_id)
            .and_then(|(_, flow)| crate::sso::client()?.logout_url(&flow, id_token.as_deref(), &after));
        match url {
            Ok(url) => url,
            Err(err) => {
                tracing::warn!("SSO logout: {}", err.message());
                None
            }
        }
    };
    for name in [EXTERNAL_LOGOUT, FLOW_ID, ID_TOKEN, RETURN_TO] {
        set_session_attribute(name, None);
    }
    crate::user::logout().map_err(|err| LibError::new(err.message()))?;
    let location = provider_url.as_deref().unwrap_or(&after);
    if asks_for_json() {
        let next = [("redirectUrl".to_string(), Value::string(location))];
        crate::web::send_json_response(Value::Map(next.into_iter().collect()));
    } else {
        crate::web::send_redirect(location);
    }
    Ok(())
}

/// A service call with authorization off, as the anonymous-all callback runs it. A failure is an error here.
fn call(name: &str, parameters: BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, LibError> {
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    let mark = ExecutionContext::with_current(|ctx| ctx.message().error_mark()).unwrap_or_default();
    let result = sync_with(name, &parameters, &options);
    let errors =
        ExecutionContext::with_current(|ctx| ctx.message().take_errors_since(mark).join("\n")).unwrap_or_default();
    match result {
        Ok(_) if !errors.is_empty() => Err(LibError::new(format!("{name}: {errors}"))),
        Ok(out) => Ok(out),
        Err(err) => Err(LibError::new(format!("{name}: {}", err.message()))),
    }
}

/// `mapProfileFields`: each rule's expression (or its source field name) against the profile attributes; a value goes
/// to `dstFieldName`, or through the rule's mapping service, whose `destinationMap` and `sourceMap` are merged.
fn map_fields(
    facade: &EntityFacade,
    auth_flow_id: &str,
    attributes: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, LibError> {
    let rules = facade
        .find("moqui.security.sso.AuthFlowFieldMap")?
        .disable_authz()
        .eq("authFlowId", Value::string(auth_flow_id))
        .order_by("ruleSeqId", false)
        .list()?;
    let mut out = BTreeMap::new();
    for rule in rules.values() {
        let expression = match field(rule, "dstFieldExpression") {
            text if text.is_empty() => field(rule, "srcFieldName"),
            text => text,
        };
        if expression.is_empty() {
            continue;
        }
        // A plain name with no expression is the claim of that name and nothing else: never a name of the script
        // context or of the engine (what a delegated mapping stores, `ConfigurationServices.store#IdentityProvider`).
        let plain_claim = field(rule, "dstFieldExpression").is_empty()
            && expression.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !expression.starts_with(|c: char| c.is_ascii_digit());
        let value = if plain_claim {
            attributes.get(&expression).cloned().unwrap_or(Value::Null)
        } else {
            let _frame = crate::script::ContextFrame::push();
            for (name, value) in attributes {
                crate::script::set_context_name(name, value.clone()).map_err(|err| LibError::new(err.message()))?;
            }
            // A claim the provider did not send is no value, as a missing name in a Groovy binding.
            match crate::script::eval_value(&expression) {
                Ok(value) => value,
                Err(err) => {
                    tracing::debug!("AuthFlowFieldMap {expression}: {}", err.message());
                    Value::Null
                }
            }
        };
        // Groovy truth, as `if (srcFieldValue)`: false and a zero number are no value too.
        if is_empty(&value) || !groovy_truth(&value) {
            continue;
        }
        let destination = field(rule, "dstFieldName");
        let register_id = field(rule, "mappingServiceRegisterId");
        if register_id.is_empty() {
            out.insert(destination, value);
            continue;
        }
        let register = facade
            .find("moqui.service.ServiceRegister")?
            .disable_authz()
            .eq("serviceRegisterId", Value::string(&register_id))
            .one()?
            .ok_or_else(|| LibError::new(format!("ServiceRegister {register_id} not found")))?;
        let mut parameters = BTreeMap::new();
        parameters.insert("srcFieldValue".to_string(), value);
        parameters.insert("dstFieldName".to_string(), Value::string(destination));
        let mapped = call(&field(&register, "serviceName"), parameters)?;
        for key in ["destinationMap", "sourceMap"] {
            if let Some(Value::Map(map)) = mapped.get(key) {
                out.extend(map.iter().map(|(name, value)| (name.clone(), value.clone())));
            }
        }
    }
    Ok(out)
}

/// False for `false` and a zero number; the empty values are `is_empty`.
fn groovy_truth(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::I32(number) => *number != 0,
        Value::I64(number) => *number != 0,
        Value::F64(number) => *number != 0.0,
        Value::Decimal(number) => !number.is_zero(),
        _ => true,
    }
}

fn now_value() -> Value {
    crate::user::now_value()
}

/// `MoquiSecurityGrantedAccessAdapter.adapt` for one profile, in its own transaction, so a failure part way leaves the
/// account and its groups as they were. Returns the username to log in as.
fn sync_account(
    facade: &EntityFacade,
    flow: &EntityValue,
    profile: &SsoProfile,
    username: &str,
) -> Result<String, LibError> {
    let tx = facade.transactions_for(ACCOUNT)?;
    let username = tx.run(TransactionAttribute::ForceNew, None, || {
        sync_account_rows(facade, flow, profile, username)
    })?;
    // Once the account is committed, in a transaction of its own: recording the verified address never fails or
    // undoes a sign-in. A row another sign-in of the account made at the same moment is as good, so a failure here
    // (that one, or any other) is logged and the sign-in goes on; the next sign-in records it.
    let noted = tx.run(TransactionAttribute::ForceNew, None, || {
        note_verified_address(facade, flow, profile, &username)
    });
    if let Err(err) = noted {
        tracing::warn!(
            "AuthFlow {}: the verified address of {username} was not recorded: {}",
            field(flow, "authFlowId"),
            err.message()
        );
    }
    Ok(username)
}

fn sync_account_rows(
    facade: &EntityFacade,
    flow: &EntityValue,
    profile: &SsoProfile,
    username: &str,
) -> Result<String, LibError> {
    let auth_flow_id = field(flow, "authFlowId");
    let mut mapped = map_fields(facade, &auth_flow_id, &profile.attributes)?;
    // An address the provider has not verified is not the account's: a password reset by email finds an account by it
    // (SEC-ADM-11). `email_verified` speaks of the `email` claim only, so a mapped address is taken only when it is
    // that claim's value: a field map of another claim (`nickname`, which the user sets) onto `emailAddress` writes
    // nothing (SEC-ADM-85). The account keeps the address it has; a new one gets none.
    if let Some(address) = mapped.get("emailAddress") {
        let verified_email = profile.attributes.get("email").map(to_plain_string).unwrap_or_default();
        let is_verified_email = email_verified(profile)
            && !verified_email.trim().is_empty()
            && to_plain_string(address)
                .trim()
                .eq_ignore_ascii_case(verified_email.trim());
        if !is_verified_email {
            mapped.remove("emailAddress");
            tracing::info!(
                "AuthFlow {auth_flow_id}: the email address of {username} is not taken, as the provider did not say it \
                 is verified (email_verified of the email claim)"
            );
        }
    }
    let existing = match linked_account(facade, &auth_flow_id, &profile.id)? {
        Some(account) => Some(account),
        None => facade
            .find(ACCOUNT)?
            .disable_authz()
            .eq("username", Value::string(username))
            .use_cache(false)
            .one()?,
    };
    if let Some(account) = existing.as_ref() {
        // A closed account (disabled for good, or ended) is not signed in, so it is not linked, changed or given a
        // group either: the login would refuse it only after the sync had written.
        if crate::user::user_account_closed(&field(account, "userId")).map_err(|err| LibError::new(err.message()))? {
            return Err(LibError::new(format!(
                "AuthFlow {auth_flow_id}: the account {} is disabled or ended",
                field(account, "username")
            )));
        }
        let linked_id = field(account, "externalUserId");
        let linked_flow = field(account, "externalAuthFlowId");
        if linked_id.is_empty() {
            // An account found by its name alone, with no provider id of its own, is linked only by the flow's rule.
            link_allowed(facade, flow, profile, account)?;
        } else if linked_id != profile.id {
            return Err(LibError::new(format!(
                "AuthFlow {auth_flow_id}: the account {username} is linked to another user of the provider"
            )));
        } else if !linked_flow.is_empty() && linked_flow != auth_flow_id {
            // found by its name: the same id, of another provider
            return Err(LibError::new(format!(
                "AuthFlow {auth_flow_id}: the account {username} is linked to another provider"
            )));
        } else if linked_flow.is_empty() {
            unscoped_link_allowed(facade, &auth_flow_id, account)?;
        }
    }
    // The sign-in that makes the account, or first names its provider on it, is the one that may give the default group.
    let first_sign_in = existing.as_ref().is_none_or(|account| {
        field(account, "externalUserId").is_empty() || field(account, "externalAuthFlowId").is_empty()
    });
    let mut parameters = mapped;
    parameters.insert("externalUserId".to_string(), Value::string(&profile.id));
    // the provider the id is of: no other provider signs the account in by it
    if !profile.id.is_empty() {
        parameters.insert("externalAuthFlowId".to_string(), Value::string(&auth_flow_id));
    }
    let (user_id, username) = match existing {
        Some(account) => {
            let user_id = field(&account, "userId");
            let username = field(&account, "username");
            parameters.insert("userId".to_string(), Value::string(&user_id));
            parameters.insert("username".to_string(), Value::string(&username));
            call("org.moqui.impl.UserServices.update#UserAccount", parameters)?;
            (user_id, username)
        }
        None => {
            parameters.insert("username".to_string(), Value::string(username));
            let created = call("create#moqui.security.UserAccount", parameters)?;
            let user_id = created.get("userId").map(to_plain_string).unwrap_or_default();
            (user_id, username.to_string())
        }
    };
    if user_id.is_empty() {
        return Err(LibError::new(format!("no UserAccount for {username}")));
    }

    let now = now_value();
    let current = active_members(facade, &user_id)?;
    // Somebody ended a membership of the account before it was linked: the sign-in does not make up for it.
    let gives_default = first_sign_in && !has_ended_member(facade, &user_id)?;
    let held: BTreeSet<String> = current.iter().map(|member| field(member, "userGroupId")).collect();
    // The groups the flow's role maps name are the ones a sign-in gives and ends; every other membership is left as an
    // administrator made it, and a group a sign-in may not give (privileged, or granting a sealed permission) is neither
    // given nor ended whatever the rows say.
    let role_maps = facade
        .find("moqui.security.sso.AuthFlowRoleMap")?
        .disable_authz()
        .eq("authFlowId", Value::string(&auth_flow_id))
        .list()?;
    let roles = profile_roles(profile);
    let mut managed = BTreeSet::new();
    let mut wanted = BTreeSet::new();
    for row in role_maps.values() {
        let group = field(row, "userGroupId");
        if group.is_empty() {
            continue;
        }
        if !sso_may_give(facade, &group)? {
            tracing::warn!(
                "AuthFlow {auth_flow_id}: the role map of {} names {group}, a privileged group or one that grants a sealed \
                 permission, which a sign-in never gives; passed over",
                field(row, "roleName")
            );
            continue;
        }
        if roles.contains(&field(row, "roleName")) {
            wanted.insert(group.clone());
        }
        managed.insert(group);
    }
    for group in &wanted {
        if !held.contains(group) {
            add_member(facade, group, &user_id, &now)?;
        }
    }
    let default_group = Some(field(flow, "defaultUserGroupId")).filter(|group| !group.is_empty());
    let default_group = match default_group {
        Some(group) if !sso_may_give(facade, &group)? => {
            tracing::warn!(
                "AuthFlow {auth_flow_id}: the default group {group} is privileged or grants a sealed permission, which a \
                 sign-in never gives; passed over"
            );
            String::new()
        }
        Some(group) => group,
        None => String::new(),
    };
    for member in &current {
        let group = field(member, "userGroupId");
        if managed.contains(&group) && !wanted.contains(&group) && group != default_group {
            let mut parameters = BTreeMap::new();
            parameters.insert(
                "userGroupMemberId".to_string(),
                member.get("userGroupMemberId").cloned().unwrap_or(Value::Null),
            );
            parameters.insert("thruDate".to_string(), now.clone());
            call("update#moqui.security.UserGroupMember", parameters)?;
        }
    }
    if gives_default && !default_group.is_empty() && active_members(facade, &user_id)?.is_empty() {
        add_member(facade, &default_group, &user_id, &now)?;
    }
    Ok(username)
}

fn add_member(facade: &EntityFacade, group: &str, user_id: &str, now: &Value) -> Result<(), LibError> {
    let mut parameters = BTreeMap::new();
    parameters.insert("userGroupId".to_string(), Value::string(group));
    parameters.insert("userId".to_string(), Value::string(user_id));
    parameters.insert("fromDate".to_string(), now.clone());
    // A returning role fills the gap up to the next scheduled membership. An empty period grants nothing.
    let future = facade
        .find("moqui.security.UserGroupMember")?
        .disable_authz()
        .use_cache(false)
        .eq("userGroupId", Value::string(group))
        .eq("userId", Value::string(user_id))
        .condition(crate::entity::Condition::greater("fromDate", now.clone()))
        .order_by("fromDate", false)
        .list()?;
    if let Some(start) = future.iter().find_map(|row| {
        let start = row.get("fromDate")?;
        crate::user::grant_not_ended(row.get("thruDate"), start).then_some(start)
    }) {
        parameters.insert("thruDate".to_string(), start.clone());
    }
    call("create#moqui.security.UserGroupMember", parameters).map(|_| ())
}

/// Whether a sign-in may give a membership in the group: never a privileged group, and never one that grants a sealed
/// permission now or later (the effective lists of `user-facade` `authz`), the two things only a member or a holder gives.
fn sso_may_give(facade: &EntityFacade, group: &str) -> Result<bool, LibError> {
    if super::security_checks::privileged_groups().contains(group)
        || !super::protected_grants(facade, group)?.is_empty()
    {
        return Ok(false);
    }
    let sealed = super::security_checks::sealed_permissions();
    let now = crate::user::now_value();
    let grants = facade
        .find("moqui.security.UserGroupPermission")?
        .disable_authz()
        .eq("userGroupId", Value::string(group))
        .use_cache(false)
        .list()?;
    Ok(!grants.values().iter().any(|row| {
        sealed.contains(&field(row, "userPermissionId")) && crate::user::grant_not_ended(row.get("thruDate"), &now)
    }))
}

/// The account this provider's id is linked to. A provider's id (an OpenID `sub`) is unique at that provider only, so
/// the link is the id with the provider it is of (`UserAccount.externalAuthFlowId`): an account another provider is
/// named on is never found here, whatever id this provider asserts, so a second provider (one with other users, or one
/// run or configured by somebody else) speaks only for its own accounts. An account with the id and no provider named
/// (linked by hand, or before providers were told apart) is found when it is the only such one, and the sign-in then
/// names this provider on it, under [`unscoped_link_allowed`].
fn linked_account(
    facade: &EntityFacade,
    auth_flow_id: &str,
    external_id: &str,
) -> Result<Option<EntityValue>, LibError> {
    if external_id.is_empty() {
        return Ok(None);
    }
    let accounts = facade
        .find(ACCOUNT)?
        .disable_authz()
        .eq("externalUserId", Value::string(external_id))
        .use_cache(false)
        .list()?;
    let of = |flow_id: &str| -> Vec<&EntityValue> {
        accounts
            .values()
            .iter()
            .filter(|account| field(account, "externalAuthFlowId") == flow_id)
            .collect()
    };
    match (of(auth_flow_id).as_slice(), of("").as_slice()) {
        ([account], _) | ([], [account]) => Ok(Some((*account).clone())),
        ([], []) => Ok(None),
        _ => Err(LibError::new(format!(
            "AuthFlow {auth_flow_id}: more than one account is linked to this user of the provider; an administrator \
             names the provider on one (externalAuthFlowId)"
        ))),
    }
}

/// Whether this sign-in may take `account`, which carries the provider's id with no provider named, and name this
/// provider on it: any account while this is the only enabled sign-in provider (the id can be of no other), and with
/// several only an account in no privileged group and no group granting a sealed permission ([`sso_may_give`]). For
/// those an administrator names the provider, so a second provider never takes an administrator's account by asserting
/// its id.
fn unscoped_link_allowed(facade: &EntityFacade, auth_flow_id: &str, account: &EntityValue) -> Result<(), LibError> {
    let others = facade
        .find("moqui.security.sso.AuthFlow")?
        .disable_authz()
        .use_cache(false)
        .list()?
        .values()
        .iter()
        .any(|row| {
            field(row, "authFlowId") != auth_flow_id && field(row, "disabled") != "Y" && field(row, "inbound") != "Y"
        });
    if !others {
        return Ok(());
    }
    for member in active_members(facade, &field(account, "userId"))? {
        let group = field(&member, "userGroupId");
        if !sso_may_give(facade, &group)? {
            return Err(LibError::new(format!(
                "AuthFlow {auth_flow_id}: the account {} is in {group}, privileged or granting a sealed permission, and \
                 names no provider while several are enabled; an administrator names it (externalAuthFlowId)",
                field(account, "username")
            )));
        }
    }
    Ok(())
}

/// `AuthFlow.accountLinkEnumId`: an existing account is linked by the provider's verified email address.
const LINK_VERIFIED_EMAIL: &str = "AflVerifiedEmail";

/// Whether the provider says the profile's email address is verified: an `email_verified` claim that is true.
fn email_verified(profile: &SsoProfile) -> bool {
    profile
        .attributes
        .get("email_verified")
        .is_some_and(|value| to_plain_string(value) == "true")
}

/// Whether this sign-in may link `account`, an existing account with no provider id: only under the flow's
/// `AflVerifiedEmail` rule, with an `email_verified` claim that is true and an `email` equal to the account's address
/// (ignoring case), and never an account in a group a sign-in may not give ([`sso_may_give`]). A provider's username
/// alone links nothing: whoever configures or runs the provider would otherwise sign in as any account by its name.
fn link_allowed(
    facade: &EntityFacade,
    flow: &EntityValue,
    profile: &SsoProfile,
    account: &EntityValue,
) -> Result<(), LibError> {
    let refuse = |why: &str| {
        LibError::new(format!(
            "AuthFlow {}: the account {} exists and is not linked to this provider: {why}",
            field(flow, "authFlowId"),
            field(account, "username")
        ))
    };
    if field(flow, "accountLinkEnumId") != LINK_VERIFIED_EMAIL {
        return Err(refuse(
            "the provider links no existing account; an administrator links it",
        ));
    }
    let claim = |name: &str| profile.attributes.get(name).map(to_plain_string).unwrap_or_default();
    let email = claim("email");
    let address = field(account, "emailAddress");
    if !email_verified(profile) || email.trim().is_empty() || !email.trim().eq_ignore_ascii_case(address.trim()) {
        return Err(refuse(
            "the provider gave no verified email address equal to the account's",
        ));
    }
    for member in active_members(facade, &field(account, "userId"))? {
        let group = field(&member, "userGroupId");
        if !sso_may_give(facade, &group)? {
            return Err(refuse(&format!(
                "it is in {group}, privileged or granting a sealed permission; an administrator links it"
            )));
        }
    }
    Ok(())
}

const VERIFIED_ADDRESS: &str = "moqui.security.public.VerifiedAddress";

/// Record that the provider verified the account's address (mr-pass plan/design-smithy.md §5.5, N-SSO-VERIFIED): a
/// `VerifiedAddress` row for the account and its current `emailAddress`, when there is none. Only under a flow whose
/// rule trusts the provider's verified address (`AflVerifiedEmail`, the trust that links an existing account by it),
/// with an `email_verified` claim that is true and an `email` equal to the account's address after this sign-in's
/// field maps were applied (ignoring case). So "an address the site trusts" is a stored fact, which a push by key or
/// token is judged by as a page is, and an account that registered through a provider needs no mail link. Any other
/// sign-in writes nothing, and a row that is there is left as it is. The caller runs this after the account's
/// transaction, in one of its own, and only logs its failure.
fn note_verified_address(
    facade: &EntityFacade,
    flow: &EntityValue,
    profile: &SsoProfile,
    username: &str,
) -> Result<(), LibError> {
    if field(flow, "accountLinkEnumId") != LINK_VERIFIED_EMAIL {
        return Ok(());
    }
    let claim = |name: &str| profile.attributes.get(name).map(to_plain_string).unwrap_or_default();
    let email = claim("email");
    if claim("email_verified") != "true" || email.trim().is_empty() {
        return Ok(());
    }
    let Some(account) = facade
        .find(ACCOUNT)?
        .disable_authz()
        .eq("username", Value::string(username))
        .use_cache(false)
        .one()?
    else {
        return Ok(());
    };
    let user_id = field(&account, "userId");
    // the address the account has now, as it is stored: the readers look the row up by it
    let address = field(&account, "emailAddress");
    if address.trim().is_empty() || !email.trim().eq_ignore_ascii_case(address.trim()) {
        return Ok(());
    }
    let there = facade
        .find(VERIFIED_ADDRESS)?
        .disable_authz()
        .eq("userId", Value::string(&user_id))
        .eq("emailAddress", Value::string(&address))
        .use_cache(false)
        .one()?
        .is_some();
    if there {
        return Ok(());
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = EntityValue::make(facade, VERIFIED_ADDRESS)?;
    row.set("userId", Value::string(user_id));
    row.set("emailAddress", Value::string(address));
    row.set("verifiedDate", now_value());
    row.create(facade)?;
    Ok(())
}

/// Whether a membership of the user has ended.
fn has_ended_member(facade: &EntityFacade, user_id: &str) -> Result<bool, LibError> {
    let now = crate::user::now_value();
    let rows = facade
        .find("moqui.security.UserGroupMember")?
        .disable_authz()
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .list()?;
    Ok(rows
        .values()
        .iter()
        .any(|row| !crate::user::grant_not_ended(row.get("thruDate"), &now)))
}

/// The user's `UserGroupMember` rows in date now.
fn active_members(facade: &EntityFacade, user_id: &str) -> Result<Vec<EntityValue>, LibError> {
    let now = crate::user::now_value();
    let rows = facade
        .find("moqui.security.UserGroupMember")?
        .disable_authz()
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .list()?;
    Ok(rows
        .values()
        .iter()
        .filter(|row| crate::user::grant_open(row.get("fromDate"), row.get("thruDate"), &now))
        .cloned()
        .collect())
}

/// The provider's roles; when it gave none apart, the `roles` claim among the attributes (a list, or text split on
/// commas), as the Java client reads a profile's roles.
fn profile_roles(profile: &SsoProfile) -> BTreeSet<String> {
    if !profile.roles.is_empty() {
        return profile.roles.iter().cloned().collect();
    }
    match profile.attributes.get("roles") {
        Some(Value::List(items)) => items
            .iter()
            .map(to_plain_string)
            .filter(|role| !role.is_empty())
            .collect(),
        Some(Value::String(text)) => text
            .split(',')
            .map(str::trim)
            .filter(|role| !role.is_empty())
            .map(str::to_string)
            .collect(),
        _ => BTreeSet::new(),
    }
}

#[cfg(test)]
#[path = "sso_tests.rs"]
mod tests;
