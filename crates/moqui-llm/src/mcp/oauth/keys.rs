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

//! The keys of the MCP server's OAuth clients (docs/ai/MCP.md "Keys of a client"): a client registered, or known by a
//! metadata document, with `private_key_jwt` signs each of its token requests with a key of its `jwks`, or of the set at
//! its `jwks_uri`, which is fetched as a metadata document is and kept for a day.

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::clients::{check_cimd_url, client_key_hash, client_of_with, count_hit};
use super::proof::{self, AssertionRefusal, Once, PublicKey};
use super::{millis, now, stamp, Client, OAuthError, Settings, CLIENT};
use crate::text_of;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;

/// How a client that has a key says so in its registration or its metadata document.
pub(super) const PRIVATE_KEY_JWT: &str = "private_key_jwt";
const ASSERTION_TYPE: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";
/// The most keys a client has.
const MAX_KEYS: usize = 10;
/// A key set is fetched again after a day, and for an assertion none of its keys signed once it is this old.
const KEYS_MILLIS: i64 = 24 * 3_600_000;
const RETRY_MILLIS: i64 = 5 * 60_000;

/// How a client's token requests are told to be its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientAuth {
    /// By PKCE and its redirect URI alone.
    Public,
    /// By an assertion one of these keys signed.
    Keys(Json),
    /// By an assertion a key of the set at this URL signed.
    KeysAt(String),
}

impl ClientAuth {
    /// What a registration or a metadata document says of it; a client with no key only when `required` is false.
    ///
    /// # Errors
    ///
    /// Why it is none this server takes.
    pub(super) fn of_metadata(metadata: &Json, required: bool) -> Result<Self, String> {
        let given = |name: &str| metadata.get(name).filter(|value| !value.is_null());
        match given("token_endpoint_auth_method").map(Json::as_str) {
            None | Some(Some("none")) if required => Err(format!(
                "token_endpoint_auth_method must be {PRIVATE_KEY_JWT}: this server takes only clients with a key"
            )),
            None | Some(Some("none")) => Ok(Self::Public),
            Some(Some(PRIVATE_KEY_JWT)) => {
                if given("token_endpoint_auth_signing_alg")
                    .is_some_and(|alg| !alg.as_str().is_some_and(|alg| proof::ALGORITHMS.contains(&alg)))
                {
                    return Err(format!(
                        "token_endpoint_auth_signing_alg must be {}",
                        proof::ALGORITHMS.join(" or ")
                    ));
                }
                match (given("jwks"), given("jwks_uri").map(Json::as_str)) {
                    (Some(set), None) => {
                        keys_of(set)?;
                        Ok(Self::Keys(set.clone()))
                    }
                    (None, Some(Some(uri))) => {
                        check_cimd_url(uri).map_err(|_| "jwks_uri must be https, with a path, to a public host")?;
                        Ok(Self::KeysAt(uri.to_string()))
                    }
                    _ => Err(format!("{PRIVATE_KEY_JWT} needs a jwks or a jwks_uri, not both")),
                }
            }
            Some(_) => Err(format!(
                "token_endpoint_auth_method must be none or {PRIVATE_KEY_JWT}: this server gives no client secrets"
            )),
        }
    }

    /// The kept one of a client's row.
    pub(super) fn of_row(row: &EntityValue) -> Self {
        if let Some(uri) = text_of(row, "jwksUri") {
            return Self::KeysAt(uri);
        }
        match text_of(row, "jwksJson") {
            // a set that does not read has no key, so nothing signs for the client
            Some(set) => Self::Keys(serde_json::from_str(&set).unwrap_or(Json::Null)),
            None => Self::Public,
        }
    }

    /// Set the row's fields of it. The set of a URL stays only while the URL is the same.
    pub(super) fn keep(&self, row: &mut EntityValue) {
        let (set, uri) = match self {
            Self::Public => (Value::Null, Value::Null),
            Self::Keys(set) => (Value::string(set.to_string()), Value::Null),
            Self::KeysAt(uri) if text_of(row, "jwksUri").as_deref() == Some(uri) => return,
            Self::KeysAt(uri) => (Value::Null, Value::string(uri)),
        };
        row.set("jwksJson", set);
        row.set("jwksUri", uri);
        row.set("jwksFetched", Value::Null);
    }

    /// Say it in a registration's answer.
    pub(super) fn answer(&self, body: &mut Json) {
        body["token_endpoint_auth_method"] = json!(match self {
            Self::Public => "none",
            Self::Keys(_) | Self::KeysAt(_) => PRIVATE_KEY_JWT,
        });
        match self {
            Self::Public => {}
            Self::Keys(set) => body["jwks"] = set.clone(),
            Self::KeysAt(uri) => body["jwks_uri"] = json!(uri),
        }
    }
}

/// The keys of a JWK Set that this server takes; one of another kind is passed over, as RFC 7517 §5 asks.
fn keys_of(set: &Json) -> Result<Vec<PublicKey>, String> {
    let list = set
        .get("keys")
        .and_then(Json::as_array)
        .ok_or("jwks must be an object with a list of keys")?;
    if list.len() > MAX_KEYS {
        return Err(format!("a client has {MAX_KEYS} keys at most"));
    }
    if list.iter().any(|key| key.get("d").is_some()) {
        return Err("a key of the jwks holds its private part: make another, and register the public one".to_string());
    }
    let keys: Vec<PublicKey> = list.iter().filter_map(|key| PublicKey::of_jwk(key).ok()).collect();
    if keys.is_empty() {
        return Err("the jwks holds no P-256 or Ed25519 signature key".to_string());
    }
    Ok(keys)
}

/// Reads the JSON at a client's URL: its metadata document or its key set.
pub(super) type Fetch<'a> = &'a dyn Fn(&str) -> Result<Json, String>;

fn refused(description: impl Into<String>) -> OAuthError {
    OAuthError::new(401, "invalid_client", description)
}

fn row_of(facade: &EntityFacade, client_id: &str) -> Result<Option<EntityValue>, OAuthError> {
    facade
        .find(CLIENT)
        .and_then(|find| {
            let cimd = client_id.starts_with("https://");
            find.eq("clientKeyHash", Value::string(client_key_hash(client_id, cimd)))
                .use_cache(false)
                .one()
        })
        .map_err(|error| OAuthError::server(format!("the client could not be read: {error}")))
}

/// Tell the client of a token request's `form` to be `client_id`: a client with a key by its assertion, whose [`Once`]
/// the caller takes when it uses the request; a public one by nothing here, unless the settings ask every client for a
/// key.
///
/// # Errors
///
/// `invalid_client`.
pub(super) fn authenticate(
    facade: &EntityFacade,
    base: &str,
    settings: &Settings,
    form: &BTreeMap<String, String>,
    client_id: &str,
    fetch: Fetch<'_>,
) -> Result<Option<Once>, OAuthError> {
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
    let jwt = field("client_assertion");
    let row = row_of(facade, client_id)?;
    let auth = row.as_ref().map_or(ClientAuth::Public, ClientAuth::of_row);
    if auth == ClientAuth::Public {
        if settings.require_client_key {
            return Err(refused(format!(
                "this server takes only clients with a key: register with {PRIVATE_KEY_JWT}"
            )));
        }
        if !jwt.is_empty() {
            return Err(refused("this client is registered with no key"));
        }
        return Ok(None);
    }
    let Some(row) = row else { return Ok(None) };
    if jwt.is_empty() || field("client_assertion_type") != ASSERTION_TYPE {
        return Err(refused(format!(
            "this client signs its token requests: client_assertion_type {ASSERTION_TYPE} and client_assertion are required"
        )));
    }
    let endpoint = super::token_url(base);
    let check = |keys: &[PublicKey]| proof::assertion(jwt, keys, client_id, &[base, &endpoint], now());
    let said = |error: AssertionRefusal| match error {
        AssertionRefusal::UnknownKey => refused("the client_assertion is signed by no key of this client"),
        AssertionRefusal::Refused(why) => refused(format!("the client_assertion is refused: {why}")),
    };
    let (keys, read) = kept_keys(&row, &auth);
    let age = read.map_or(i64::MAX, |read| now().saturating_sub(read));
    // keys older than a day are not trusted: the client may have withdrawn one
    if (0..KEYS_MILLIS).contains(&age) {
        match check(&keys) {
            Ok(once) => return Ok(Some(once)),
            Err(AssertionRefusal::UnknownKey) if age > RETRY_MILLIS => {}
            Err(error) => return Err(said(error)),
        }
    }
    let keys = fetched_keys(facade, settings, client_id, row, &auth, fetch)?;
    check(&keys).map(Some).map_err(said)
}

/// The keys a client's row holds and when they were read: a registered client's own set was given for good.
fn kept_keys(row: &EntityValue, auth: &ClientAuth) -> (Vec<PublicKey>, Option<i64>) {
    let read = match auth {
        ClientAuth::KeysAt(_) => millis(row, "jwksFetched"),
        _ if text_of(row, "clientIdUrl").is_some() => millis(row, "metadataFetched"),
        // of an age that is neither old nor worth another look
        _ => Some(now()),
    };
    let keys = text_of(row, "jwksJson")
        .and_then(|set| serde_json::from_str::<Json>(&set).ok())
        .and_then(|set| keys_of(&set).ok())
        .unwrap_or_default();
    (keys, read)
}

/// The client's keys as they are now: of its metadata document, or of the set at its `jwks_uri`, which is kept. A fetch
/// counts against the caller's tarpit.
fn fetched_keys(
    facade: &EntityFacade,
    settings: &Settings,
    client_id: &str,
    mut row: EntityValue,
    auth: &ClientAuth,
    fetch: Fetch<'_>,
) -> Result<Vec<PublicKey>, OAuthError> {
    let failed = |why: String| {
        tracing::warn!("the keys of the MCP OAuth client {client_id} could not be read: {why}");
        refused("the client's keys could not be read now")
    };
    let uri = match auth {
        ClientAuth::KeysAt(uri) => uri.clone(),
        _ => {
            // the document again, past its kept row; with registration off no document is fetched, and its row serves
            let client: Client = client_of_with(facade, client_id, settings, true, fetch).map_err(failed)?;
            match client.auth {
                ClientAuth::Keys(set) => return keys_of(&set).map_err(failed),
                ClientAuth::KeysAt(uri) => uri,
                ClientAuth::Public => return Err(refused("this client has no key any more: connect again")),
            }
        }
    };
    count_hit("oauth:mcp/metadata", "key set fetches")?;
    let set = fetch(&uri).map_err(failed)?;
    let keys = keys_of(&set).map_err(failed)?;
    row.set("jwksUri", Value::string(&uri));
    row.set("jwksJson", Value::string(set.to_string()));
    row.set("jwksFetched", stamp(now()));
    let kept = facade.transactions_for(CLIENT).and_then(|tx| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(CLIENT)?
                .eq(
                    "mcpOAuthClientId",
                    row.get("mcpOAuthClientId").cloned().unwrap_or(Value::Null),
                )
                .update_all(
                    ["jwksUri", "jwksJson", "jwksFetched"]
                        .map(|name| (name.to_string(), row.get(name).cloned().unwrap_or(Value::Null))),
                )
        })
    });
    if let Err(error) = kept {
        let error: Error = error;
        tracing::error!("the key set of the MCP OAuth client {client_id} was not kept: {error}");
    }
    Ok(keys)
}
