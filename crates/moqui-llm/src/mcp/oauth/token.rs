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

//! The token endpoint of the MCP server's OAuth (docs/ai/MCP.md "OAuth"): the code and refresh grants, and revocation.

use std::collections::BTreeMap;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::consent::{challenge_of, scope_ok, verifier_ok};
use super::{
    authz_off, enabled, endpoint_reply, millis, not_found, now, preflight, resource_url, stamp, Client, OAuthError,
    Settings, CLIENT, GRANT, SCOPE,
};
use crate::mcp::{HttpRequest, Reply};
use crate::text_of;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;

const LOGIN_KEY: &str = "moqui.security.UserLoginKey";

/// The answer of the token endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
}

impl Tokens {
    fn to_json(&self) -> Json {
        json!({"access_token": self.access_token, "token_type": "Bearer", "expires_in": self.expires_in,
            "refresh_token": self.refresh_token, "scope": SCOPE})
    }
}

/// `POST /oauth/mcp/token` (RFC 6749 §4.1.3, §6): form encoded, no cookie read, over TLS or loopback only.
pub fn token(factory: &ExecutionContextFactory, request: &HttpRequest) -> Reply {
    if !enabled(factory) {
        return not_found();
    }
    if request.method.eq_ignore_ascii_case("OPTIONS") {
        return preflight();
    }
    if !request.method.eq_ignore_ascii_case("POST") {
        return OAuthError::new(405, "invalid_request", "the token endpoint takes POST").reply();
    }
    if !request.secure {
        return OAuthError::request("the token endpoint is served over https only").reply();
    }
    let form: BTreeMap<String, String> = url::form_urlencoded::parse(&request.body).into_owned().collect();
    let base = crate::mcp::base_url(factory, &request.origin);
    let answered = moqui_core::user::with_client_ip(&request.client_ip, || {
        let facade = factory
            .entity()
            .ok_or_else(|| OAuthError::server("the entity facade is not installed"))?;
        let settings = Settings::of(factory);
        exchange(&facade, &base, &settings, &form)
    });
    match answered {
        Ok(tokens) => endpoint_reply(200, &tokens.to_json()),
        Err(error) => {
            if error.error == "invalid_grant" {
                tracing::info!("an MCP OAuth token request was refused: {}", error.description);
            }
            error.reply()
        }
    }
}

/// Answer a token request's form: the `authorization_code` or `refresh_token` grant.
///
/// # Errors
///
/// The RFC 6749 error.
pub fn exchange(
    facade: &EntityFacade,
    base: &str,
    settings: &Settings,
    form: &BTreeMap<String, String>,
) -> Result<Tokens, OAuthError> {
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
    let client_id = field("client_id");
    if client_id.is_empty() {
        return Err(OAuthError::new(
            401,
            "invalid_client",
            "client_id is required (this server's clients are public)",
        ));
    }
    if !field("resource").is_empty() && field("resource") != resource_url(base) {
        return Err(OAuthError::new(
            400,
            "invalid_target",
            "the resource is not this server's MCP endpoint",
        ));
    }
    if !scope_ok(field("scope")) {
        return Err(OAuthError::new(400, "invalid_scope", "the scope may be mcp only"));
    }
    let _authz = authz_off();
    match field("grant_type") {
        "authorization_code" => exchange_code(facade, settings, form, client_id),
        "refresh_token" => exchange_refresh(facade, settings, field("refresh_token"), client_id),
        "" => Err(OAuthError::request("grant_type is required")),
        _ => Err(OAuthError::new(
            400,
            "unsupported_grant_type",
            "this server takes authorization_code and refresh_token",
        )),
    }
}

/// The client id a grant's row was made for, as the client gives it: its URL for a metadata document client.
fn grant_client_id(facade: &EntityFacade, grant: &EntityValue) -> Result<String, OAuthError> {
    let id = text_of(grant, "clientId").unwrap_or_default();
    let row = facade
        .find(CLIENT)
        .and_then(|find| find.eq("clientId", Value::string(&id)).one())
        .map_err(|error| OAuthError::server(format!("the client could not be read: {error}")))?;
    Ok(row.and_then(|row| text_of(&row, "clientIdUrl")).unwrap_or(id))
}

fn read_grant(facade: &EntityFacade, field: &str, hash: &str) -> Result<Option<EntityValue>, OAuthError> {
    facade
        .find(GRANT)
        .and_then(|find| find.eq(field, Value::string(hash)).use_cache(false).one())
        .map_err(|error| OAuthError::server(format!("the grant could not be read: {error}")))
}

fn exchange_code(
    facade: &EntityFacade,
    settings: &Settings,
    form: &BTreeMap<String, String>,
    client_id: &str,
) -> Result<Tokens, OAuthError> {
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
    let (code, verifier) = (field("code"), field("code_verifier"));
    if code.is_empty() || !verifier_ok(verifier) {
        return Err(OAuthError::request(
            "code and a PKCE code_verifier (43 to 128 characters) are required",
        ));
    }
    let hashed = moqui_core::user::single_use_hash(code).map_err(|error| OAuthError::server(error.to_string()))?;
    let Some(grant) = read_grant(facade, "codeHash", &hashed)? else {
        return Err(OAuthError::grant("the code is not valid"));
    };
    let grant_id = text_of(&grant, "grantId").unwrap_or_default();
    let at = now();
    // used once: the update that marks it is the one that takes it, kept whatever happens after
    let taken = facade
        .transactions_for(GRANT)
        .and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(GRANT)?
                    .eq("grantId", Value::string(&grant_id))
                    .condition(Condition::is_null("codeUsedDate"))
                    .update_all([("codeUsedDate".to_string(), stamp(at))])
            })
        })
        .map_err(|error| OAuthError::server(format!("the code could not be taken: {error}")))?;
    if taken == 0 {
        // a code used again: whoever has it, the grant it made is no longer trusted (RFC 6749 §4.1.2)
        revoke_grant(facade, &grant_id);
        return Err(OAuthError::grant("the code was used already; its grant is revoked"));
    }
    if millis(&grant, "revokedDate").is_some() {
        return Err(OAuthError::grant("the grant is revoked"));
    }
    if millis(&grant, "codeExpireDate").is_none_or(|expire| at > expire) {
        return Err(OAuthError::grant("the code expired"));
    }
    if grant_client_id(facade, &grant)? != client_id {
        return Err(OAuthError::grant("the code was issued to another client"));
    }
    let redirect = field("redirect_uri");
    if !redirect.is_empty() && Some(redirect) != text_of(&grant, "redirectUri").as_deref() {
        return Err(OAuthError::grant("the redirect_uri is not the authorization request's"));
    }
    let challenge = text_of(&grant, "codeChallenge").unwrap_or_default();
    // in constant time, so the time does not tell how much of the challenge a guessed verifier matched
    if !moqui_lib::codec::constant_time_eq(challenge_of(verifier).as_bytes(), challenge.as_bytes()) {
        return Err(OAuthError::grant("the code_verifier does not match the code_challenge"));
    }
    let refresh = moqui_core::user::random_string(48).map_err(|error| OAuthError::server(error.to_string()))?;
    let refresh_hash =
        moqui_core::user::single_use_hash(&refresh).map_err(|error| OAuthError::server(error.to_string()))?;
    let (access, access_hash) = access_key(facade, &grant, settings)?;
    let issued = facade
        .transactions_for(GRANT)
        .and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(GRANT)?
                    .eq("grantId", Value::string(&grant_id))
                    .condition(Condition::is_null("revokedDate"))
                    .update_all([
                        ("loginKey".to_string(), Value::string(&access_hash)),
                        ("refreshHash".to_string(), Value::string(&refresh_hash)),
                        (
                            "refreshExpireDate".to_string(),
                            stamp(at + settings.refresh_days * 24 * 3_600_000),
                        ),
                        ("lastUsedDate".to_string(), stamp(at)),
                    ])
            })
        })
        .map_err(|error| OAuthError::server(format!("the grant could not be written: {error}")))?;
    if issued == 0 {
        end_key(facade, &access_hash);
        return Err(OAuthError::grant("the grant is revoked"));
    }
    note_client_use(facade, &grant);
    Ok(Tokens {
        access_token: access,
        refresh_token: refresh,
        expires_in: settings.access_minutes * 60,
    })
}

fn exchange_refresh(
    facade: &EntityFacade,
    settings: &Settings,
    refresh: &str,
    client_id: &str,
) -> Result<Tokens, OAuthError> {
    if refresh.is_empty() {
        return Err(OAuthError::request("refresh_token is required"));
    }
    let hashed = moqui_core::user::single_use_hash(refresh).map_err(|error| OAuthError::server(error.to_string()))?;
    let Some(grant) = read_grant(facade, "refreshHash", &hashed)? else {
        // a refresh token used after its successor was issued: one of the two holders is not the client (OAuth 2.1
        // §4.3.1), so the grant ends
        if let Some(replaced) = read_grant(facade, "previousRefreshHash", &hashed)? {
            revoke_grant(facade, &text_of(&replaced, "grantId").unwrap_or_default());
            return Err(OAuthError::grant(
                "the refresh token was used already; its grant is revoked",
            ));
        }
        return Err(OAuthError::grant("the refresh token is not valid"));
    };
    let grant_id = text_of(&grant, "grantId").unwrap_or_default();
    let at = now();
    if millis(&grant, "revokedDate").is_some() {
        return Err(OAuthError::grant("the grant is revoked"));
    }
    if millis(&grant, "refreshExpireDate").is_none_or(|end| at > end) {
        return Err(OAuthError::grant("the grant has ended: connect again"));
    }
    if grant_client_id(facade, &grant)? != client_id {
        return Err(OAuthError::grant("the refresh token was issued to another client"));
    }
    let next = moqui_core::user::random_string(48).map_err(|error| OAuthError::server(error.to_string()))?;
    let next_hash = moqui_core::user::single_use_hash(&next).map_err(|error| OAuthError::server(error.to_string()))?;
    let (access, access_hash) = access_key(facade, &grant, settings)?;
    // rotated only from the token presented: a second use racing this one finds it gone
    let rotated = facade
        .transactions_for(GRANT)
        .and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(GRANT)?
                    .eq("grantId", Value::string(&grant_id))
                    .eq("refreshHash", Value::string(&hashed))
                    .condition(Condition::is_null("revokedDate"))
                    .update_all([
                        ("refreshHash".to_string(), Value::string(&next_hash)),
                        ("previousRefreshHash".to_string(), Value::string(&hashed)),
                        ("loginKey".to_string(), Value::string(&access_hash)),
                        ("lastUsedDate".to_string(), stamp(at)),
                    ])
            })
        })
        .map_err(|error| OAuthError::server(format!("the grant could not be written: {error}")))?;
    if rotated == 0 {
        end_key(facade, &access_hash);
        return Err(OAuthError::grant("the refresh token is not valid"));
    }
    // the access token it replaces ends: the client has its successor
    if let Some(old) = text_of(&grant, "loginKey") {
        end_key(facade, &old);
    }
    note_client_use(facade, &grant);
    Ok(Tokens {
        access_token: access,
        refresh_token: next,
        expires_in: settings.access_minutes * 60,
    })
}

/// A new access token of the grant's user, named for its client in the user's devices; the key and its hash.
fn access_key(facade: &EntityFacade, grant: &EntityValue, settings: &Settings) -> Result<(String, String), OAuthError> {
    let user_id = text_of(grant, "userId").unwrap_or_default();
    let name = facade
        .find(CLIENT)
        .and_then(|find| {
            find.eq(
                "clientId",
                Value::string(text_of(grant, "clientId").unwrap_or_default()),
            )
            .one()
        })
        .ok()
        .flatten()
        .map(|row| Client::of_row(&row).display_name())
        .unwrap_or_else(|| "An MCP client".to_string());
    let key = moqui_core::user::make_mcp_key(&user_id, &format!("{name} (MCP)"), settings.access_minutes)
        .map_err(|error| OAuthError::server(format!("no access token was made: {error}")))?;
    let hash = moqui_core::user::hash_login_key(&key).map_err(|error| OAuthError::server(error.to_string()))?;
    Ok((key, hash))
}

/// End a login key by its hash.
fn end_key(facade: &EntityFacade, hash: &str) {
    let ended = facade.find(LOGIN_KEY).and_then(|find| {
        find.eq("loginKey", Value::string(hash))
            .update_all([("thruDate".to_string(), stamp(now()))])
    });
    if let Err(error) = ended {
        tracing::error!("an MCP access token was not ended: {error}");
    }
}

fn note_client_use(facade: &EntityFacade, grant: &EntityValue) {
    let noted = facade.find(CLIENT).and_then(|find| {
        find.eq(
            "clientId",
            Value::string(text_of(grant, "clientId").unwrap_or_default()),
        )
        .update_all([("lastUsedDate".to_string(), stamp(now()))])
    });
    if let Err(error) = noted {
        tracing::warn!("an MCP OAuth client's last use was not noted: {error}");
    }
}

/// Revoke a grant: its refresh tokens stop and its access token ends. Logged when it cannot be written.
pub fn revoke_grant(facade: &EntityFacade, grant_id: &str) {
    let _authz = authz_off();
    if let Err(error) = try_revoke(facade, grant_id) {
        tracing::error!("the MCP OAuth grant {grant_id} was not revoked: {error}");
    }
}

fn try_revoke(facade: &EntityFacade, grant_id: &str) -> Result<(), Error> {
    let grant = facade.find(GRANT)?.eq("grantId", Value::string(grant_id)).one()?;
    let Some(grant) = grant else { return Ok(()) };
    facade
        .transactions_for(GRANT)?
        .run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(GRANT)?
                .eq("grantId", Value::string(grant_id))
                .condition(Condition::is_null("revokedDate"))
                .update_all([
                    ("revokedDate".to_string(), stamp(now())),
                    ("refreshHash".to_string(), Value::Null),
                ])
        })?;
    if let Some(key) = text_of(&grant, "loginKey") {
        end_key(facade, &key);
    }
    Ok(())
}
