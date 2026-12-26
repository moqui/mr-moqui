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

use super::clients::fetch_json;
use super::consent::{challenge_of, scope_ok, verifier_ok};
use super::keys::{self, Fetch};
use super::proof::{self, Once};
use super::{
    authz_off, enabled, endpoint_reply, millis, not_found, now, preflight, resource_url, stamp, token_url, Client,
    OAuthError, Settings, CLIENT, GRANT, SCOPE,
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
    /// Bound to the client's key: a `DPoP` token, which nobody uses without a proof of it.
    pub bound: bool,
}

impl Tokens {
    pub(super) fn to_json(&self) -> Json {
        json!({"access_token": self.access_token, "token_type": if self.bound { "DPoP" } else { "Bearer" }, "expires_in": self.expires_in,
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
        let proofs: Vec<&str> = request.headers_named("dpop").collect();
        exchange(&facade, &base, &settings, &form, &proofs, &fetch_json)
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

/// What a token request proves beside its code or refresh token: the key its tokens are bound to, and the proofs, each
/// good for one request.
#[derive(Debug, Default)]
struct Proven {
    thumbprint: Option<String>,
    dpop: Option<Once>,
    client: Option<Once>,
}

fn proof_error(description: impl Into<String>) -> OAuthError {
    OAuthError::new(400, "invalid_dpop_proof", description)
}

impl Proven {
    /// The DPoP proof of the token request, from its `DPoP` headers.
    fn by_dpop(proofs: &[&str], base: &str, settings: &Settings) -> Result<Self, OAuthError> {
        match proofs {
            [] if settings.require_dpop => Err(proof_error(
                "this server gives only tokens bound to a key: send a DPoP proof (RFC 9449)",
            )),
            [] => Ok(Self::default()),
            [one] => {
                let accepted = proof::dpop(one, "POST", &token_url(base), None, now())
                    .map_err(|why| proof_error(format!("the DPoP proof is refused: {why}")))?;
                Ok(Self {
                    thumbprint: Some(accepted.thumbprint),
                    dpop: Some(accepted.once),
                    client: None,
                })
            }
            _ => Err(proof_error("one DPoP proof is taken")),
        }
    }

    /// Refuse a request without the key `grant` is bound to, if it is bound to one.
    fn holds_key_of(&self, grant: &EntityValue) -> Result<(), OAuthError> {
        match text_of(grant, "dpopThumbprint") {
            Some(bound) if self.thumbprint.as_deref() != Some(bound.as_str()) => Err(OAuthError::grant(
                "it is bound to a key: send a DPoP proof signed with that key",
            )),
            _ => Ok(()),
        }
    }

    /// Take the proofs, each a first use on every member of the cluster.
    fn take(&self) -> Result<(), OAuthError> {
        let first = |once: &Option<Once>, error: fn() -> OAuthError| match once.as_ref().map(Once::take) {
            None | Some(Ok(true)) => Ok(()),
            Some(Ok(false)) => Err(error()),
            Some(Err(why)) => Err(OAuthError::server(format!("the proof could not be checked: {why}"))),
        };
        first(&self.dpop, || proof_error("the DPoP proof was used already"))?;
        first(&self.client, || {
            OAuthError::new(401, "invalid_client", "the client_assertion was used already")
        })
    }
}

/// Answer a token request's form: the `authorization_code` or `refresh_token` grant, with its `DPoP` headers. `fetch`
/// reads a client's keys at their URL.
///
/// # Errors
///
/// The RFC 6749 error.
pub fn exchange(
    facade: &EntityFacade,
    base: &str,
    settings: &Settings,
    form: &BTreeMap<String, String>,
    proofs: &[&str],
    fetch: Fetch<'_>,
) -> Result<Tokens, OAuthError> {
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
    // an assertion may name the client alone; the name is checked with it
    let asserted = proof::assertion_client(field("client_assertion")).unwrap_or_default();
    let client_id = match field("client_id") {
        "" => asserted.as_str(),
        given => given,
    };
    if client_id.is_empty() {
        return Err(OAuthError::new(401, "invalid_client", "client_id is required"));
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
    let mut proven = Proven::by_dpop(proofs, base, settings)?;
    proven.client = keys::authenticate(facade, base, settings, form, client_id, fetch)?;
    match field("grant_type") {
        "authorization_code" => exchange_code(facade, settings, form, client_id, &proven),
        "refresh_token" => exchange_refresh(facade, settings, field("refresh_token"), client_id, &proven),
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
    let id = text_of(grant, "mcpOAuthClientId").unwrap_or_default();
    let row = facade
        .find(CLIENT)
        .and_then(|find| find.eq("mcpOAuthClientId", Value::string(&id)).one())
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
    proven: &Proven,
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
    let grant_id = text_of(&grant, "mcpOAuthGrantId").unwrap_or_default();
    let at = now();
    // what can fail for this server's own reasons first, with the code not taken yet: a server_error then leaves the
    // client's retry a first use, not a reuse that would revoke the grant
    let issued_to = grant_client_id(facade, &grant)?;
    let open = account_open(facade, &text_of(&grant, "userId").unwrap_or_default())?;
    // a code for a key is not used up by one without it
    proven.holds_key_of(&grant)?;
    proven.take()?;
    let (access, access_hash) = access_key(facade, &grant, settings)?;
    // used once: the update that marks it is the one that takes it, kept whatever happens after
    let taken = facade
        .transactions_for(GRANT)
        .and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(GRANT)?
                    .eq("mcpOAuthGrantId", Value::string(&grant_id))
                    .condition(Condition::is_null("codeUsedDate"))
                    .update_all([("codeUsedDate".to_string(), stamp(at))])
            })
        })
        .map_err(|error| {
            end_key(facade, &access_hash);
            OAuthError::server(format!("the code could not be taken: {error}"))
        })?;
    // the token made above is kept only when every check below passes
    let refused = |error: OAuthError| {
        end_key(facade, &access_hash);
        error
    };
    if taken == 0 {
        // a code used again: whoever has it, the grant it made is no longer trusted (RFC 6749 §4.1.2)
        revoke_grant(facade, &grant_id);
        return Err(refused(OAuthError::grant(
            "the code was used already; its grant is revoked",
        )));
    }
    if millis(&grant, "revokedDate").is_some() {
        return Err(refused(OAuthError::grant("the grant is revoked")));
    }
    if millis(&grant, "codeExpireDate").is_none_or(|expire| at > expire) {
        return Err(refused(OAuthError::grant("the code expired")));
    }
    if issued_to != client_id {
        return Err(refused(OAuthError::grant("the code was issued to another client")));
    }
    let redirect = field("redirect_uri");
    if !redirect.is_empty() && Some(redirect) != text_of(&grant, "redirectUri").as_deref() {
        return Err(refused(OAuthError::grant(
            "the redirect_uri is not the authorization request's",
        )));
    }
    let challenge = text_of(&grant, "codeChallenge").unwrap_or_default();
    // in constant time, so the time does not tell how much of the challenge a guessed verifier matched
    if !moqui_lib::codec::constant_time_eq(challenge_of(verifier).as_bytes(), challenge.as_bytes()) {
        return Err(refused(OAuthError::grant(
            "the code_verifier does not match the code_challenge",
        )));
    }
    // an account disabled for good or past its end gets no token, and its grant ends
    if !open {
        revoke_grant(facade, &grant_id);
        return Err(refused(OAuthError::grant(
            "the account may not sign in; the grant is revoked",
        )));
    }
    let (refresh, refresh_hash) = refresh_token(&grant_id).map_err(refused)?;
    let issued = facade
        .transactions_for(GRANT)
        .and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(GRANT)?
                    .eq("mcpOAuthGrantId", Value::string(&grant_id))
                    .condition(Condition::is_null("revokedDate"))
                    .update_all([
                        ("loginKey".to_string(), Value::string(&access_hash)),
                        ("refreshHash".to_string(), Value::string(&refresh_hash)),
                        (
                            "refreshExpireDate".to_string(),
                            stamp(at + settings.refresh_days * 24 * 3_600_000),
                        ),
                        ("lastUsedDate".to_string(), stamp(at)),
                        ("dpopThumbprint".to_string(), bound_to(proven)),
                    ])
            })
        })
        .map_err(|error| {
            end_key(facade, &access_hash);
            OAuthError::server(format!("the grant could not be written: {error}"))
        })?;
    if issued == 0 {
        end_key(facade, &access_hash);
        return Err(OAuthError::grant("the grant is revoked"));
    }
    note_client_use(facade, &grant);
    Ok(Tokens {
        access_token: access,
        refresh_token: refresh,
        expires_in: settings.access_minutes * 60,
        bound: proven.thumbprint.is_some(),
    })
}

/// The grant's `dpopThumbprint` from here on.
fn bound_to(proven: &Proven) -> Value {
    proven.thumbprint.as_deref().map_or(Value::Null, Value::string)
}

/// A refresh token of `grant_id`: `<grantId>.<random>`, and its stored hash. The grant it names is found by the id, so
/// any token of the grant but its current one, the one before it or older, is known as a reuse.
fn refresh_token(grant_id: &str) -> Result<(String, String), OAuthError> {
    let random = moqui_core::user::random_string(48).map_err(|error| OAuthError::server(error.to_string()))?;
    let token = format!("{grant_id}.{random}");
    let hash = moqui_core::user::single_use_hash(&token).map_err(|error| OAuthError::server(error.to_string()))?;
    Ok((token, hash))
}

fn exchange_refresh(
    facade: &EntityFacade,
    settings: &Settings,
    refresh: &str,
    client_id: &str,
    proven: &Proven,
) -> Result<Tokens, OAuthError> {
    if refresh.is_empty() {
        return Err(OAuthError::request("refresh_token is required"));
    }
    let Some((grant_id, _)) = refresh
        .split_once('.')
        .filter(|(id, rest)| !id.is_empty() && !rest.is_empty())
    else {
        return Err(OAuthError::grant("the refresh token is not valid"));
    };
    let hashed = moqui_core::user::single_use_hash(refresh).map_err(|error| OAuthError::server(error.to_string()))?;
    let Some(grant) = read_grant(facade, "mcpOAuthGrantId", grant_id)? else {
        return Err(OAuthError::grant("the refresh token is not valid"));
    };
    let at = now();
    if millis(&grant, "revokedDate").is_some() {
        return Err(OAuthError::grant("the grant is revoked"));
    }
    let current = text_of(&grant, "refreshHash").unwrap_or_default();
    if !moqui_lib::codec::constant_time_eq(current.as_bytes(), hashed.as_bytes()) {
        // a token of the grant that is not its current one: used after its successor was issued, so one of its holders
        // is not the client (OAuth 2.1 §4.3.1); the grant ends. The grant id is random, so only a holder of one of its
        // tokens can name it
        revoke_grant(facade, grant_id);
        return Err(OAuthError::grant(
            "the refresh token was used already; its grant is revoked",
        ));
    }
    if millis(&grant, "refreshExpireDate").is_none_or(|end| at > end) {
        return Err(OAuthError::grant("the grant has ended: connect again"));
    }
    if grant_client_id(facade, &grant)? != client_id {
        return Err(OAuthError::grant("the refresh token was issued to another client"));
    }
    // a client that proves a key from now on has its grant bound to it
    proven.holds_key_of(&grant)?;
    proven.take()?;
    // an account disabled for good or past its end gets no token, and its grant ends; one that cannot be read now
    // keeps its grant, and the token presented stays good for a retry
    if !account_open(facade, &text_of(&grant, "userId").unwrap_or_default())? {
        revoke_grant(facade, grant_id);
        return Err(OAuthError::grant("the account may not sign in; the grant is revoked"));
    }
    let (next, next_hash) = refresh_token(grant_id)?;
    let (access, access_hash) = access_key(facade, &grant, settings)?;
    let rotated = rotate(
        facade,
        grant_id,
        &hashed,
        &next_hash,
        &access_hash,
        bound_to(proven),
        at,
    )?;
    after_rotation(facade, grant_id, rotated, &access_hash)?;
    // the access token it replaces ends: the client has its successor
    if let Some(old) = text_of(&grant, "loginKey") {
        end_key(facade, &old);
    }
    note_client_use(facade, &grant);
    Ok(Tokens {
        access_token: access,
        refresh_token: next,
        expires_in: settings.access_minutes * 60,
        bound: proven.thumbprint.is_some(),
    })
}

/// Rotate the grant's refresh token from `presented` (a hash) to `next`, with its new access token: only from the token
/// presented, so a second use racing this one finds it gone. `bound_to` is the key the tokens are bound to from here on.
/// Whether it rotated.
pub(super) fn rotate(
    facade: &EntityFacade,
    grant_id: &str,
    presented: &str,
    next: &str,
    access_hash: &str,
    bound_to: Value,
    at: i64,
) -> Result<bool, OAuthError> {
    let rotated = facade
        .transactions_for(GRANT)
        .and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(GRANT)?
                    .eq("mcpOAuthGrantId", Value::string(grant_id))
                    .eq("refreshHash", Value::string(presented))
                    .condition(Condition::is_null("revokedDate"))
                    .update_all([
                        ("refreshHash".to_string(), Value::string(next)),
                        ("loginKey".to_string(), Value::string(access_hash)),
                        ("lastUsedDate".to_string(), stamp(at)),
                        ("dpopThumbprint".to_string(), bound_to.clone()),
                    ])
            })
        })
        .map_err(|error| OAuthError::server(format!("the grant could not be written: {error}")))?;
    Ok(rotated > 0)
}

/// After [`rotate`]: one that did not rotate lost a race with another use of the same token, a reuse as any other, so
/// the access token just made ends and the grant is revoked.
pub(super) fn after_rotation(
    facade: &EntityFacade,
    grant_id: &str,
    rotated: bool,
    access_hash: &str,
) -> Result<(), OAuthError> {
    if rotated {
        return Ok(());
    }
    end_key(facade, access_hash);
    revoke_grant(facade, grant_id);
    Err(OAuthError::grant(
        "the refresh token was used already; its grant is revoked",
    ))
}

/// A new access token of the grant's user, named for its client in the user's devices; the key and its hash. The
/// caller checked the account.
fn access_key(facade: &EntityFacade, grant: &EntityValue, settings: &Settings) -> Result<(String, String), OAuthError> {
    let user_id = text_of(grant, "userId").unwrap_or_default();
    let grant_id = text_of(grant, "mcpOAuthGrantId").unwrap_or_default();
    let name = facade
        .find(CLIENT)
        .and_then(|find| {
            find.eq(
                "mcpOAuthClientId",
                Value::string(text_of(grant, "mcpOAuthClientId").unwrap_or_default()),
            )
            .one()
        })
        .ok()
        .flatten()
        .map(|row| Client::of_row(&row).display_name())
        .unwrap_or_else(|| "An MCP client".to_string());
    let key = moqui_core::user::make_mcp_key(&user_id, &grant_id, &format!("{name} (MCP)"), settings.access_minutes)
        .map_err(|error| OAuthError::server(format!("no access token was made: {error}")))?;
    let hash = moqui_core::user::hash_login_key(&key).map_err(|error| OAuthError::server(error.to_string()))?;
    Ok((key, hash))
}

#[cfg(test)]
thread_local! {
    /// A test's account read that fails ([`account_open`]).
    pub(super) static FAIL_ACCOUNT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether `user_id`'s account is open: known, not disabled for good, not past its end date.
///
/// # Errors
///
/// `server_error` when the account cannot be read: not a closed account, so its grant stays.
fn account_open(facade: &EntityFacade, user_id: &str) -> Result<bool, OAuthError> {
    let unread = |error: Error| {
        tracing::error!("the account of an MCP OAuth grant could not be read: {error}");
        OAuthError::server("the account could not be read")
    };
    #[cfg(test)]
    if FAIL_ACCOUNT_READ.with(std::cell::Cell::get) {
        return Err(unread(Error::new("a test's failed read")));
    }
    let Some(row) = facade
        .find("moqui.security.UserAccount")
        .and_then(|find| find.eq("userId", Value::string(user_id)).one())
        .map_err(unread)?
    else {
        return Ok(false);
    };
    let Some(username) = text_of(&row, "username") else {
        return Ok(false);
    };
    moqui_core::user::account_open(&username).map_err(|error| unread(error.into()))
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
            "mcpOAuthClientId",
            Value::string(text_of(grant, "mcpOAuthClientId").unwrap_or_default()),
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
    let grant = facade
        .find(GRANT)?
        .eq("mcpOAuthGrantId", Value::string(grant_id))
        .one()?;
    let Some(grant) = grant else { return Ok(()) };
    facade
        .transactions_for(GRANT)?
        .run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(GRANT)?
                .eq("mcpOAuthGrantId", Value::string(grant_id))
                .condition(Condition::is_null("revokedDate"))
                .update_all([
                    ("revokedDate".to_string(), stamp(now())),
                    ("refreshHash".to_string(), Value::Null),
                ])
        })?;
    if let Some(key) = text_of(&grant, "loginKey") {
        end_key(facade, &key);
    }
    // and every other key of the grant still open
    facade
        .find(LOGIN_KEY)?
        .eq("userId", Value::string(text_of(&grant, "userId").unwrap_or_default()))
        .eq(
            "description",
            Value::string(format!("{}{grant_id}", moqui_core::user::MCP_GRANT_MARK)),
        )
        .condition(Condition::greater("thruDate", stamp(now())))
        .update_all([("thruDate".to_string(), stamp(now()))])?;
    Ok(())
}
