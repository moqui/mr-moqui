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

//! The MCP server's OAuth clients (docs/ai/MCP.md "OAuth"): the redirect URI rules, registration (RFC 7591) and Client
//! ID Metadata Documents.

use std::time::Duration;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::keys::{ClientAuth, Fetch};
use super::{
    authz_off, enabled, endpoint_reply, millis, not_found, now, preflight, stamp, OAuthError, Registration, Settings,
    CLIENT, SCOPE,
};
use crate::mcp::{HttpRequest, Reply};
use crate::text_of;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;

/// The longest client name kept, and the most redirect URIs a client has.
const MAX_NAME: usize = 100;
const MAX_REDIRECTS: usize = 10;
pub(super) const MAX_URI: usize = 2000;
/// A metadata document's size cap and time limit, and how long it is kept before it is fetched again.
const CIMD_BYTES: u64 = 64 * 1024;
const CIMD_TIMEOUT: Duration = Duration::from_secs(5);
const CIMD_MILLIS: i64 = 24 * 3_600_000;

/// The host of a URI, lower case, and whether it is a loopback name: none for one that is not an absolute http(s) URI
/// with a host, or that has user info or a fragment.
pub(super) fn uri_host(uri: &str) -> Option<(String, String)> {
    let parsed = url::Url::parse(uri).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || uri.contains('#')
    {
        return None;
    }
    let host = match parsed.host()? {
        url::Host::Domain(name) => name.to_ascii_lowercase(),
        url::Host::Ipv4(address) => address.to_string(),
        url::Host::Ipv6(address) => format!("[{address}]"),
    };
    Some((parsed.scheme().to_string(), host))
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

/// Why `uri` is not a redirect URI a client may have, if it is not: an absolute URI with no user info, fragment or
/// white space, either to a loopback host (`127.0.0.1`, `[::1]`, `localhost`; http or https: Claude Code and other
/// clients on the user's own computer), or https to one of `hosts` (`oauth-redirect-hosts`, `claude.ai` by default;
/// none when it is empty).
pub fn check_redirect(uri: &str, hosts: &[String]) -> Result<(), String> {
    if uri.is_empty() || uri.len() > MAX_URI || uri.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{uri:?} is not a redirect URI"));
    }
    let Some((scheme, host)) = uri_host(uri) else {
        return Err(format!(
            "{uri} is not an absolute http or https URI with a host and no user info or fragment"
        ));
    };
    if is_loopback(&host) {
        return Ok(());
    }
    if scheme != "https" {
        return Err(format!(
            "{uri} must be https (http only to 127.0.0.1, [::1] or localhost)"
        ));
    }
    if !hosts.contains(&host) {
        return Err(format!(
            "{uri} names {host}, which this server does not allow for OAuth clients (oauth-redirect-hosts)"
        ));
    }
    Ok(())
}

/// A client name as shown: what a reader sees of it ([`moqui_lib::visible`]), one line, at most [`MAX_NAME`].
fn clean_name(name: &str) -> String {
    let (seen, _) = moqui_lib::visible::visible_text(name);
    let one_line: String = seen
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    one_line.chars().take(MAX_NAME).collect()
}

/// A client of the MCP server, from its row or its metadata document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub client_id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
    /// Known by a metadata document at its `client_id`, whose host stands behind it; a registered client's name is its
    /// own word.
    pub cimd: bool,
    /// How its token requests are told to be its own.
    pub auth: ClientAuth,
}

impl Client {
    pub(super) fn of_row(row: &EntityValue) -> Self {
        let redirect_uris = text_of(row, "redirectUrisJson")
            .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
            .unwrap_or_default();
        let url = text_of(row, "clientIdUrl");
        Self {
            client_id: url
                .clone()
                .or_else(|| text_of(row, "mcpOAuthClientId"))
                .unwrap_or_default(),
            name: clean_name(&text_of(row, "clientName").unwrap_or_default()),
            redirect_uris,
            cimd: url.is_some(),
            auth: ClientAuth::of_row(row),
        }
    }

    /// The name shown: the client's own, else its address or id.
    pub fn display_name(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        if self.cimd {
            if let Some((_, host)) = uri_host(&self.client_id) {
                return host;
            }
        }
        "An MCP client".to_string()
    }
}

/// The redirect URIs of a registration or a metadata document, each checked.
fn redirect_uris_of(value: Option<&Json>, hosts: &[String]) -> Result<Vec<String>, String> {
    let Some(list) = value.and_then(Json::as_array).filter(|list| !list.is_empty()) else {
        return Err("redirect_uris must be a list of at least one URI".to_string());
    };
    if list.len() > MAX_REDIRECTS {
        return Err(format!("at most {MAX_REDIRECTS} redirect URIs are taken"));
    }
    let mut uris = Vec::new();
    for uri in list {
        let Some(uri) = uri.as_str() else {
            return Err("each redirect URI must be a string".to_string());
        };
        check_redirect(uri, hosts)?;
        if !uris.iter().any(|known| known == uri) {
            uris.push(uri.to_string());
        }
    }
    Ok(uris)
}

/// Why the client metadata is not one of a client of this server, if it is not: only the code and refresh grants.
fn check_grants(metadata: &Json) -> Result<(), String> {
    if let Some(grants) = metadata.get("grant_types").and_then(Json::as_array) {
        if grants
            .iter()
            .any(|grant| !matches!(grant.as_str(), Some("authorization_code" | "refresh_token")))
        {
            return Err("grant_types may be authorization_code and refresh_token only".to_string());
        }
    }
    if let Some(types) = metadata.get("response_types").and_then(Json::as_array) {
        if types.iter().any(|kind| kind.as_str() != Some("code")) {
            return Err("response_types may be code only".to_string());
        }
    }
    Ok(())
}

/// Why `url` cannot be a metadata document client's id, if it cannot: https with a path, no user info, fragment or
/// query parts that are not plain, not to this machine.
pub fn check_cimd_url(url: &str) -> Result<(), String> {
    let Some((scheme, host)) = uri_host(url).filter(|_| url.len() <= MAX_URI) else {
        return Err("the client_id URL is not an https URL".to_string());
    };
    let path_ok = url::Url::parse(url).is_ok_and(|parsed| parsed.path().len() > 1);
    if scheme != "https" || !path_ok || is_loopback(&host) || host.ends_with(".localhost") {
        return Err("a client_id URL must be https, with a path, to a public host".to_string());
    }
    Ok(())
}

/// The client a Client ID Metadata Document at `url` describes: its `client_id` must be `url`, how it proves
/// its token requests and its redirect URIs are checked as a registration's.
///
/// # Errors
///
/// Why the document does not describe a client this server takes.
pub fn cimd_client(url: &str, document: &Json, settings: &Settings) -> Result<Client, String> {
    check_cimd_url(url)?;
    if document.get("client_id").and_then(Json::as_str) != Some(url) {
        return Err("the metadata document's client_id is not its own URL".to_string());
    }
    check_grants(document)?;
    let auth = ClientAuth::of_metadata(document, settings.require_client_key)?;
    let redirect_uris = redirect_uris_of(document.get("redirect_uris"), &settings.redirect_hosts)?;
    Ok(Client {
        client_id: url.to_string(),
        name: clean_name(document.get("client_name").and_then(Json::as_str).unwrap_or_default()),
        redirect_uris,
        cimd: true,
        auth,
    })
}

/// Fetch a metadata document or a key set: a public https address only, no redirect, [`CIMD_BYTES`] at most, [`CIMD_TIMEOUT`].
pub(super) fn fetch_json(url: &str) -> Result<Json, String> {
    check_cimd_url(url)?;
    let client = moqui_lib::http::RestClient::new()
        .deny_internal_addresses(true)
        .https_only(true)
        .redirects(0, false)
        .connect_timeout(CIMD_TIMEOUT)
        .timeout(CIMD_TIMEOUT)
        .max_response_bytes(CIMD_BYTES);
    let response = client
        .get(url)
        .header("accept", "application/json")
        .send(false)
        .map_err(|error| format!("{url} could not be fetched: {error}"))?;
    if response.status() != 200 {
        return Err(format!("{url} answered HTTP {}", response.status()));
    }
    serde_json::from_slice(response.bytes()).map_err(|_| format!("{url} did not answer JSON"))
}

/// The client `client_id` names: a registered one by its row, or a metadata document client (an https `client_id`)
/// from its row while it is fresh, else fetched and kept. `registration` decides which kinds are taken: with it off, a
/// metadata document is not fetched again, and its kept row serves.
///
/// # Errors
///
/// Why there is no such client.
pub fn client_of(facade: &EntityFacade, client_id: &str, settings: &Settings) -> Result<Client, String> {
    client_of_with(facade, client_id, settings, false, &fetch_json)
}

/// The SHA-256 (hex) a client's row is unique by (`clientKeyHash`): of `cimd:` and a metadata document client's URL, or
/// of `dcr:` and a registered client's id.
pub(super) fn client_key_hash(client: &str, cimd: bool) -> String {
    use sha2::Digest;
    let kind = if cimd { "cimd" } else { "dcr" };
    moqui_lib::codec::hex_encode(&sha2::Sha256::digest(format!("{kind}:{client}").as_bytes()))
}

/// [`client_of`] with the metadata document fetched by `fetch` (the tests' fixture), `again` also when its row is fresh.
pub(super) fn client_of_with(
    facade: &EntityFacade,
    client_id: &str,
    settings: &Settings,
    again: bool,
    fetch: Fetch<'_>,
) -> Result<Client, String> {
    let _authz = authz_off();
    if client_id.is_empty() || client_id.len() > MAX_URI {
        return Err("client_id is missing".to_string());
    }
    if !client_id.starts_with("https://") {
        if settings.registration == Registration::CimdOnly {
            return Err("this server takes only clients known by a metadata document (an https client_id)".to_string());
        }
        let row = facade
            .find(CLIENT)
            .and_then(|find| find.eq("mcpOAuthClientId", Value::string(client_id)).one())
            .map_err(|error| format!("the client could not be read: {error}"))?;
        return match row.filter(|row| text_of(row, "clientIdUrl").is_none()) {
            Some(row) => Ok(Client::of_row(&row)),
            None => Err("no such client: register it first".to_string()),
        };
    }
    let key_hash = client_key_hash(client_id, true);
    let row = facade
        .find(CLIENT)
        .and_then(|find| {
            find.eq("clientKeyHash", Value::string(&key_hash))
                .use_cache(false)
                .one()
        })
        .map_err(|error| format!("the client could not be read: {error}"))?;
    let fresh = row
        .as_ref()
        .and_then(|row| millis(row, "metadataFetched"))
        .is_some_and(|at| (0..CIMD_MILLIS).contains(&(now() - at)));
    if let Some(row) = &row {
        if (fresh && !again) || settings.registration == Registration::Off {
            return Ok(Client::of_row(row));
        }
    } else if settings.registration == Registration::Off {
        return Err("this server takes no new clients".to_string());
    }
    // each fetch counts against the caller's tarpit (`oauth:mcp/metadata`), so no one makes this server fetch at will
    check_cimd_url(client_id)?;
    count_hit("oauth:mcp/metadata", "metadata document fetches").map_err(|error| error.description)?;
    let document = fetch(client_id)?;
    let client = cimd_client(client_id, &document, settings)?;
    if let Err(error) = keep_cimd(facade, row, &client, &document) {
        tracing::error!("the metadata document of the MCP OAuth client {client_id} was not kept: {error}");
    }
    Ok(client)
}

/// Keep a fetched metadata document on its client's row, made when there is none. Two first fetches at once both make
/// a row: the unique `clientKeyHash` refuses the second, which then updates the row the first made.
pub(super) fn keep_cimd(
    facade: &EntityFacade,
    row: Option<EntityValue>,
    client: &Client,
    document: &Json,
) -> Result<(), Error> {
    let key_hash = client_key_hash(&client.client_id, true);
    // read again: another request may have kept it since this one looked
    let row = match row {
        Some(row) => Some(row),
        None => facade
            .find(CLIENT)?
            .eq("clientKeyHash", Value::string(&key_hash))
            .use_cache(false)
            .one()?,
    };
    let made = row.is_none();
    let mut value = match row {
        Some(row) => row,
        None => {
            let mut value = facade.make_value(CLIENT)?;
            value.set("mcpOAuthClientId", Value::string(new_id()?));
            value.set("clientIdUrl", Value::string(&client.client_id));
            value.set("clientKeyHash", Value::string(&key_hash));
            value.set("createdDate", stamp(now()));
            value
        }
    };
    fill_cimd(&mut value, client, document);
    let tx = facade.transactions_for(CLIENT)?;
    if !made {
        return tx.run(TransactionAttribute::ForceNew, None, || value.update(facade));
    }
    if tx
        .run(TransactionAttribute::ForceNew, None, || value.create(facade))
        .is_ok()
    {
        return Ok(());
    }
    let Some(mut existing) = facade
        .find(CLIENT)?
        .eq("clientKeyHash", Value::string(&key_hash))
        .use_cache(false)
        .one()?
    else {
        return Err(Error::new("the client row could be neither made nor found"));
    };
    fill_cimd(&mut existing, client, document);
    tx.run(TransactionAttribute::ForceNew, None, || existing.update(facade))
}

fn fill_cimd(value: &mut EntityValue, client: &Client, document: &Json) {
    value.set("clientName", Value::string(&client.name));
    value.set(
        "redirectUrisJson",
        Value::string(json!(client.redirect_uris).to_string()),
    );
    value.set("metadataJson", Value::string(document.to_string()));
    value.set("metadataFetched", stamp(now()));
    client.auth.keep(value);
    if text_of(value, "createdDate").is_none() {
        value.set("createdDate", stamp(now()));
    }
}

/// A new random id: 32 URL-safe characters.
pub(super) fn new_id() -> Result<String, Error> {
    moqui_core::user::random_string(32).map_err(Error::from)
}

/// `POST /oauth/mcp/register` (RFC 7591): a client with its exact redirect URIs, public or with a key. The request counts against the
/// client address's tarpit (`oauth:mcp/register`).
pub fn register(factory: &ExecutionContextFactory, request: &HttpRequest) -> Reply {
    if !enabled(factory) {
        return not_found();
    }
    if request.method.eq_ignore_ascii_case("OPTIONS") {
        return preflight();
    }
    match registered(factory, request) {
        Ok(body) => endpoint_reply(201, &body),
        Err(error) => error.reply(),
    }
}

fn registered(factory: &ExecutionContextFactory, request: &HttpRequest) -> Result<Json, OAuthError> {
    if !request.method.eq_ignore_ascii_case("POST") {
        return Err(OAuthError::new(405, "invalid_request", "registration takes POST"));
    }
    let settings = Settings::of(factory);
    if settings.registration != Registration::Open {
        return Err(OAuthError::new(
            403,
            "access_denied",
            "this server takes no registrations: a client is known by its metadata document (an https client_id)",
        ));
    }
    moqui_core::user::with_client_ip(&request.client_ip, || count_hit("oauth:mcp/register", "registrations"))?;
    let content_type = request.header("content-type").unwrap_or_default();
    if !content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(OAuthError::request("the body must be application/json"));
    }
    let metadata: Json = serde_json::from_slice(&request.body)
        .ok()
        .filter(Json::is_object)
        .ok_or_else(|| OAuthError::new(400, "invalid_client_metadata", "the body is not a JSON object"))?;
    let auth = check_grants(&metadata)
        .and_then(|()| ClientAuth::of_metadata(&metadata, settings.require_client_key))
        .map_err(|why| OAuthError::new(400, "invalid_client_metadata", why))?;
    let redirect_uris = redirect_uris_of(metadata.get("redirect_uris"), &settings.redirect_hosts)
        .map_err(|why| OAuthError::new(400, "invalid_redirect_uri", why))?;
    let name = clean_name(metadata.get("client_name").and_then(Json::as_str).unwrap_or_default());
    let facade = factory
        .entity()
        .ok_or_else(|| OAuthError::server("the entity facade is not installed"))?;
    let at = now();
    let client_id = create_client(&facade, &name, &redirect_uris, &auth, &request.client_ip, at).map_err(|error| {
        tracing::error!("an MCP OAuth client was not registered: {error}");
        OAuthError::server("the client could not be registered")
    })?;
    let mut body = json!({
        "client_id": client_id,
        "client_id_issued_at": at / 1000,
        "redirect_uris": redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "scope": SCOPE,
    });
    auth.answer(&mut body);
    if !name.is_empty() {
        body["client_name"] = json!(name);
    }
    Ok(body)
}

/// Make a registered client's row: its new id.
fn create_client(
    facade: &EntityFacade,
    name: &str,
    redirect_uris: &[String],
    auth: &ClientAuth,
    client_ip: &str,
    at: i64,
) -> Result<String, Error> {
    let _authz = authz_off();
    let client_id = new_id()?;
    let mut row = facade.make_value(CLIENT)?;
    row.set("mcpOAuthClientId", Value::string(&client_id));
    row.set("clientKeyHash", Value::string(client_key_hash(&client_id, false)));
    row.set("clientName", Value::string(name));
    row.set("redirectUrisJson", Value::string(json!(redirect_uris).to_string()));
    auth.keep(&mut row);
    row.set("createdDate", stamp(at));
    let address: String = client_ip.chars().take(60).collect();
    row.set("registeredByAddress", Value::string(address));
    facade
        .transactions_for(CLIENT)?
        .run(TransactionAttribute::ForceNew, None, || row.create(facade))?;
    Ok(client_id)
}

/// Count a request against the caller's AT_LLM tarpit (`artifact`, `oauth:mcp/register` or `oauth:mcp/metadata`): the
/// signed-in user's, else the client address's (`with_client_ip`). 429 past it; refused too when it cannot be counted.
pub(super) fn count_hit(artifact: &str, what: &str) -> Result<(), OAuthError> {
    use moqui_core::context::{Authz, ErrorKind, Tarpit};
    let Some(counted) = ExecutionContext::with_current(|ec| {
        let pushed = ec.push_checked("AT_LLM", artifact, "view", Authz::NotRequired, Tarpit::Count, None);
        if pushed.is_ok() {
            let _ = ec.pop();
        }
        pushed
    }) else {
        tracing::error!("the MCP OAuth {what} could not be counted: no execution context");
        return Err(OAuthError::server(format!("the {what} could not be counted")));
    };
    match counted {
        Ok(()) => Ok(()),
        Err(error) if ErrorKind::of(&error) == ErrorKind::Tarpit => Err(OAuthError::new(
            429,
            "invalid_request",
            format!(
                "too many {what} from here; try again in {} seconds",
                error.retry_after().unwrap_or(60)
            ),
        )),
        Err(error) => {
            tracing::error!("the MCP OAuth {what} could not be counted: {error}");
            Err(OAuthError::server(format!("the {what} could not be counted")))
        }
    }
}
