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

//! The A2A 1.0 server (plans/archive/LLM-A2A-Assist.md 4.15, D9, D10; docs/ai/A2A.md), off by default (`llm-facade` `a2a
//! enabled`). It is an adapter over the one run model: a context is a conversation, a task is a run of the `a2a`
//! surface, and the task states are the run states, whose wire values are A2A's.
//!
//! Both bindings: JSON-RPC 2.0 at `POST /a2a` ([`jsonrpc`]) and HTTP+JSON under `/a2a/` ([`rest`]), over the same
//! operations ([`ops`]): SendMessage (blocking, or `returnImmediately`), SendStreamingMessage, GetTask, ListTasks
//! (an owner-scoped keyset cursor, the page's history and artifacts loaded in a few queries), CancelTask,
//! SubscribeToTask, the push notification configs ([`push`], delivered from an outbox, token-authenticated as the
//! 1.0 schema has it) and the extended agent card ([`card`]). A stream projects the run's stored, sequenced events:
//! the task first, then `statusUpdate` for each state and `artifactUpdate` for the text of the `response` artifact,
//! closing on a terminal or interrupted state.
//!
//! A request is authenticated here, on the request pool: `Authorization: Bearer <login key>`, HTTP Basic with an
//! app password (or a login key as the password), or the `api_key`/`login_key` header; only over TLS, a believed
//! proxy's https or loopback. The caller needs `A2aServerUse` and `AgentUse`, and reaches only agents whose
//! `AgentDefinition` has `exposeA2a` and serves `a2a`. Every task lookup is owner-scoped: another user's task is not
//! found. A write the agent wants waits for its human owner: the task goes to `TASK_STATE_AUTH_REQUIRED` with a link
//! the owner opens in Moqui to decide, and resumes on its own afterwards; a remote caller can never approve.
//! A blocking send's wait, a cancel's wait and a stream run on a thread of their own ([`Answer`]), not on a request
//! worker; the host caps them per node and per user.

mod access;
pub mod card;
pub mod client;
pub mod jsonrpc;
pub mod ops;
pub mod push;
pub mod rest;
pub mod types;

#[cfg(test)]
#[path = "follow_tests.rs"]
mod follow_tests;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use serde_json::{json, Value as Json};

use moqui_core::context::{client_text, is_refusal_kind, ErrorKind, ExecutionContextFactory};
pub use types::A2aError;

/// An HTTP request to `/a2a` as the host hands it over.
#[derive(Clone, Debug, Default)]
pub struct HttpRequest {
    pub method: String,
    /// The path after `/a2a`: empty or `/` for JSON-RPC, else an HTTP+JSON path such as `/message:send`.
    pub path: String,
    pub query: Vec<(String, String)>,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Credentials may be taken: TLS, a believed proxy's https, or a client on this machine (the host's
    /// `secure_transport`: behind a believed proxy, the client it names).
    pub secure: bool,
    pub client_ip: String,
    pub origin: Origin,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Every value of a header that must be there once.
    pub fn headers_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The token of an `Authorization` header of `scheme`, in any case (RFC 9110 §11.1).
    pub fn authorization(&self, scheme: &str) -> Option<&str> {
        let (given, token) = self.header("authorization")?.trim().split_once(' ')?;
        given.eq_ignore_ascii_case(scheme).then(|| token.trim())
    }

    pub fn query_value(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Where the request came in, for the URLs the server advertises ([`card::base_url`]).
#[derive(Clone, Debug, Default)]
pub struct Origin {
    /// Over TLS or a believed proxy's https.
    pub https: bool,
    /// The peer is a proxy whose forwarding headers are believed (`client-ip-header` and its trusted proxies): only
    /// then are `X-Forwarded-Proto` and `X-Forwarded-Host` read, and only with `trust-forwarded-headers`.
    pub believed: bool,
    pub host: Option<String>,
    pub forwarded_proto: Option<String>,
    pub forwarded_host: Option<String>,
    /// `X-Forwarded-Port`, read only from a believed proxy (the MCP transport's origin check).
    pub forwarded_port: Option<String>,
}

/// A whole response.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn json(status: u16, body: &Json) -> Self {
        Self {
            status,
            headers: vec![
                ("content-type".to_string(), "application/json".to_string()),
                ("cache-control".to_string(), "no-store".to_string()),
            ],
            body: body.to_string(),
        }
    }

    #[must_use]
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }
}

/// A frame sink of a stream: `Some(text)` is one SSE frame, `None` a keep-alive comment; false when the client is
/// gone.
pub type Sink<'a> = &'a mut dyn FnMut(Option<&str>) -> bool;

/// The host's check of whether a wait or a stream should stop: the server stops, or the client closed the request. A
/// wait or stream calls it at least every second while nothing comes ([`crate::run::stream::POLL`]), as the Assist
/// stream does, rather than noticing a closed client only when it next writes.
pub type Stop<'a> = &'a dyn Fn() -> bool;

/// What the host does with a request.
pub enum Answer {
    Reply(Reply),
    /// The response comes from `finish`, on a thread of the host's own (a blocking send's or a cancel's wait), given
    /// the host's [`Stop`]. The host counts it against `user_id`'s waits and streams.
    Later {
        user_id: String,
        finish: Box<dyn FnOnce(Stop<'_>) -> Reply + Send>,
    },
    /// A `text/event-stream` written by `write` on a thread of the host's own, until it returns, given the host's
    /// [`Stop`]; counted as a wait.
    Stream {
        user_id: String,
        write: Box<dyn FnOnce(Sink<'_>, Stop<'_>) + Send>,
    },
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Answer::Reply(reply) => f.debug_tuple("Reply").field(reply).finish(),
            Answer::Later { .. } => f.write_str("Later"),
            Answer::Stream { .. } => f.write_str("Stream"),
        }
    }
}

/// Whether the server is on: the `llm-facade` and its `a2a` are both enabled. The switch is read from the running
/// conf, so it changes while the server runs (plans/archive/Runtime-Config.md §3.8); the facade's is read once.
pub fn enabled(factory: &ExecutionContextFactory) -> bool {
    crate::facade(factory).enabled() && factory.conf_flag("llm-facade/a2a", "enabled", false)
}

/// Whether a browser page at `origin` (a request's `Origin`) may call the A2A server (plans/archive/LLM-A2A-Assist2.md AS9):
/// one of the exact `https` origins of `llm-facade/a2a@allow-origins`, read on each request. Empty, the default, is
/// none: A2A clients are servers, and a page calls only when an admin names its site.
pub fn cors_allowed(factory: &ExecutionContextFactory, origin: &str) -> bool {
    origin_listed(&factory.conf_setting("llm-facade/a2a", "allow-origins"), origin)
}

/// Whether `origin` is one of `list` (comma separated): both exact `https` origins with no path, query or user,
/// compared as origins (case, the default port). A listed value that is not one is logged and never matches; there is
/// no wildcard.
pub fn origin_listed(list: &str, origin: &str) -> bool {
    let exact = |text: &str| {
        let text = text.trim();
        let rest = text
            .strip_prefix("https://")
            .or_else(|| text.strip_prefix("HTTPS://"))?;
        if rest.is_empty() || rest.contains(['/', '?', '#', '@', '*', ' ']) {
            return None;
        }
        moqui_core::web::origin::SiteOrigin::parse(text)
    };
    let Some(wanted) = exact(origin) else {
        return false;
    };
    list.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| match exact(entry) {
            Some(listed) => listed == wanted,
            None => {
                tracing::error!(
                    "llm-facade/a2a@allow-origins names {entry}, which is not an https origin such as \
                     https://app.example.com; it allows nothing"
                );
                false
            }
        })
}

/// A request's user, authenticated, and the base URL the server is reached at.
#[derive(Clone, Debug)]
pub struct Caller {
    pub user_id: String,
    pub base_url: String,
    /// The agents the caller's `LlmApiClient` allows ([`protocol_client`]); `None` for any the server
    /// exposes.
    pub agents: Option<Vec<String>>,
    /// The credential the request came with, asked about again while its stream or push notifications go on
    /// ([`access::Access`]).
    pub(crate) credential: Option<crate::gateway::Credential>,
}

/// The permissions a caller needs.
const PERMISSIONS: [&str; 2] = ["A2aServerUse", "AgentUse"];

impl Caller {
    pub(crate) fn access(&self) -> access::Access {
        access::Access::new(&self.user_id, self.credential.clone())
    }

    /// Whether the caller's client allows `agent_id`.
    pub fn allows(&self, agent_id: &str) -> bool {
        self.agents
            .as_ref()
            .is_none_or(|agents| agents.iter().any(|allowed| allowed == agent_id))
    }
}

/// The plain error of a request refused before either binding reads it, in the HTTP+JSON shape.
fn refusal(status: u16, name: &str, message: &str) -> Reply {
    Reply::json(
        status,
        &json!({"error": {"code": status, "status": name, "message": message}}),
    )
}

/// What the credentials of a request came to ([`log_in`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Login {
    /// No `Authorization`, `api_key` or `login_key` header.
    None,
    /// Credentials over plain HTTP from anyone but loopback: refused before they are looked at.
    Insecure,
    /// They are not valid.
    Invalid,
    /// The user they logged in, in the context in place, and the credential as an `LlmApiClient` names it.
    User(String, crate::gateway::Credential),
}

/// Log the request's user in from its headers, as the A2A and MCP servers take them: `Authorization: Bearer <login
/// key>` (when `bearer`), HTTP Basic with an app password or a login key as the password (never the account
/// password), or the `api_key`/`login_key` header (when `api_key`); only over TLS, a believed proxy's https or
/// loopback. A key made for one service alone signs in only when it is of `scope` (the MCP server's `mcp`, its OAuth
/// access tokens); with none, only the account's keys.
pub(crate) fn log_in(
    factory: &ExecutionContextFactory,
    request: &HttpRequest,
    bearer: bool,
    api_key: bool,
    scope: Option<&str>,
) -> Login {
    use crate::gateway::Credential;
    let authorization = request
        .header("authorization")
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let key = request
        .header("api_key")
        .or_else(|| request.header("login_key"))
        .map(str::trim)
        .filter(|key| !key.is_empty());
    if authorization.is_none() && key.is_none() {
        return Login::None;
    }
    if !request.secure {
        return Login::Insecure;
    }
    let by_key = |key: &str| -> Option<Credential> {
        match scope {
            Some(scope) => moqui_core::user::login_user_key_for(key, scope).ok()?,
            None => moqui_core::user::login_user_key(key).ok()?,
        }
        moqui_core::user::hash_login_key(key).ok().map(Credential::LoginKey)
    };
    let credential = moqui_core::user::with_client_ip(&request.client_ip, || -> Option<Credential> {
        if let Some(header) = authorization {
            // a DPoP token (RFC 9449) is a key of the scope; that server checks its proof (mcp/server.rs authenticate)
            let dpop = request.authorization("DPoP").filter(|_| scope.is_some());
            if let Some(token) = request.authorization("Bearer").or(dpop) {
                return if bearer { by_key(token) } else { None };
            }
            let (username, password) = moqui_core::web::basic_credentials(header)?;
            if moqui_core::user::looks_like_app_password(&password)
                && moqui_core::user::login_app_password(&username, &password, "ai").is_ok()
            {
                let facade = factory.entity()?;
                return crate::gateway::app_password_owner(&facade, &password)
                    .map(|(id, _)| Credential::AppPassword(id));
            }
            // a login key as the password, as git hosts take personal access tokens; never the account password
            if password.len() == 40 {
                if let Some(credential) = by_key(&password) {
                    let user = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
                    if username.is_empty() || user.eq_ignore_ascii_case(&username) {
                        return Some(credential);
                    }
                    let _ = moqui_core::user::logout();
                }
            }
            return None;
        }
        key.filter(|_| api_key).and_then(by_key)
    });
    let user_id = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    match (user_id, credential) {
        (Some(user_id), Some(credential)) => Login::User(user_id, credential),
        _ => Login::Invalid,
    }
}

/// The agents the `LlmApiClient` rows of a credential ([`log_in`]) let it call over the A2A or MCP server (`scope`
/// `a2a` or `mcp`), as `gateway::client_of` reads them for the gateway.
///
/// `Ok(None)` when no row of the credential has the scope: an account's own key or app password, or one whose rows are
/// for another protocol (a developer's key with a gateway row, used for MCP too), bounded by its user's permissions
/// alone. `Ok(Some(agents))` when one has: the agents the user's rows with the scope that are not disabled allow, empty
/// for any agent the server exposes (with several rows, an agent any one allows). Each use is noted as the gateway
/// notes it.
///
/// # Errors
///
/// Returns why the credential is refused: its rows with the scope are another user's, or all disabled; or the rows
/// cannot be read.
pub(crate) fn protocol_client(
    facade: &moqui_core::entity::EntityFacade,
    credential: &crate::gateway::Credential,
    user_id: &str,
    scope: &str,
) -> Result<Option<Vec<String>>, String> {
    client_agents(facade, credential, user_id, scope, true).unwrap_or_else(|error| {
        tracing::error!("the LlmApiClient of a {scope} call could not be read: {error}");
        Err("the client could not be read".to_string())
    })
}

/// [`protocol_client`], with a row that cannot be read as an error of its own; the use is noted when `note`.
pub(crate) fn client_agents(
    facade: &moqui_core::entity::EntityFacade,
    credential: &crate::gateway::Credential,
    user_id: &str,
    scope: &str,
    note: bool,
) -> Result<Result<Option<Vec<String>>, String>, moqui_lib::error::Error> {
    use crate::gateway::{list_of, note_use, Credential, LLM_API_CLIENT};
    let (field, value) = match credential {
        Credential::LoginKey(hash) => ("loginKey", hash),
        Credential::AppPassword(id) => ("appPasswordId", id),
    };
    let rows = facade
        .find(LLM_API_CLIENT)?
        .eq(field, moqui_lib::object::Value::string(value))
        .disable_authz()
        .list()?;
    let scoped: Vec<&moqui_core::entity::EntityValue> = rows
        .iter()
        .filter(|row| list_of(row, "scopes").iter().any(|listed| listed == scope))
        .collect();
    if scoped.is_empty() {
        return Ok(Ok(None));
    }
    let mine: Vec<&moqui_core::entity::EntityValue> = scoped
        .iter()
        .copied()
        .filter(|row| crate::text_of(row, "userId").as_deref() == Some(user_id))
        .collect();
    if mine.is_empty() {
        return Ok(Err(format!(
            "the LlmApiClient of this credential for {scope} is another user's"
        )));
    }
    let enabled: Vec<&moqui_core::entity::EntityValue> = mine
        .iter()
        .copied()
        .filter(|row| crate::flag_of(row, "disabled") != Some(true))
        .collect();
    if enabled.is_empty() {
        let ids: Vec<String> = mine
            .iter()
            .filter_map(|row| crate::text_of(row, "llmApiClientId"))
            .collect();
        return Ok(Err(format!("client {} is disabled", ids.join(", "))));
    }
    let mut agents = Vec::new();
    for row in enabled {
        if note {
            note_use(facade, row);
        }
        match crate::allowed_agents::of(facade, row)? {
            Some(allowed) => agents.extend(allowed),
            None => return Ok(Ok(Some(Vec::new()))),
        }
    }
    // limited to no agent (the last one's row gone): refused, for an empty list is every agent to the caller
    if agents.is_empty() {
        return Ok(Err(format!("the {scope} client of this credential may call no agent")));
    }
    agents.sort();
    agents.dedup();
    Ok(Ok(Some(agents)))
}

/// Log the request's user in from its headers ([`log_in`]).
///
/// # Errors
///
/// Returns the reply to send: 401 (with `WWW-Authenticate`) without valid credentials, 403 over plain HTTP, without
/// the permissions, or when the `LlmApiClient` rows of the credential are disabled or have not the `a2a` scope.
pub fn authenticate(factory: &ExecutionContextFactory, request: &HttpRequest) -> Result<Caller, Reply> {
    let conf = crate::facade(factory).conf().a2a.clone();
    let unauthorized = |message: &str| {
        refusal(401, "UNAUTHENTICATED", message)
            .with_header("www-authenticate", "Bearer realm=\"a2a\", Basic realm=\"a2a\"")
    };
    let (user_id, credential) = match log_in(factory, request, conf.security.bearer, conf.security.api_key, None) {
        Login::User(user_id, credential) => (user_id, credential),
        Login::None => {
            return Err(unauthorized(
                "credentials are required: a Bearer login key, or Basic with an app password",
            ))
        }
        Login::Insecure => {
            return Err(refusal(
                403,
                "PERMISSION_DENIED",
                "credentials over plain HTTP are refused; use HTTPS",
            ))
        }
        Login::Invalid => return Err(unauthorized("the credentials are not valid")),
    };
    let permitted = |permission: &str| moqui_core::user::has_permission(permission).unwrap_or(false);
    if !PERMISSIONS.into_iter().all(permitted) {
        return Err(refusal(
            403,
            "PERMISSION_DENIED",
            "this needs the A2aServerUse and AgentUse permissions",
        ));
    }
    let facade = factory
        .entity()
        .ok_or_else(|| refusal(500, "INTERNAL", "Internal error"))?;
    let agents = protocol_client(&facade, &credential, &user_id, "a2a")
        .map_err(|message| refusal(403, "PERMISSION_DENIED", &message))?;
    Ok(Caller {
        user_id,
        base_url: card::base_url(factory, &request.origin),
        agents,
        credential: Some(credential),
    })
}

/// Serve a request to `/a2a` or under it, on a request worker: JSON-RPC at the root, HTTP+JSON below it. 404 while
/// the server is off.
pub fn serve(factory: &Arc<ExecutionContextFactory>, request: &HttpRequest) -> Answer {
    if !enabled(factory) {
        return Answer::Reply(refusal(404, "NOT_FOUND", "the A2A server is off"));
    }
    let caller = match authenticate(factory, request) {
        Ok(caller) => caller,
        Err(reply) => return Answer::Reply(reply),
    };
    if request.path.is_empty() || request.path == "/" {
        jsonrpc::serve(factory, &caller, request)
    } else {
        rest::serve(factory, &caller, request)
    }
}

/// An error of an operation as the caller may read it: a tarpit is 429 with its seconds (the plain shape, before
/// either binding's), anything that is not an A2A error is logged and answered as an internal error.
pub(crate) enum Failure {
    A2a(A2aError),
    Reply(Reply),
}

impl From<A2aError> for Failure {
    fn from(error: A2aError) -> Self {
        Failure::A2a(error)
    }
}

impl Failure {
    /// A failure of the framework: a tarpit or an unavailable pool is said, and so is a refusal by its kind, as
    /// INVALID_PARAMS with its own client text, written for the caller as a service's is, without a script's stack or
    /// the other indented diagnostic lines ([`moqui_core::context::client_text`]): a model the caller named that is not
    /// there or is turned off, [`crate::registry::Registry::resolve_model`]; MD5-5. Anything else, a fault, is logged
    /// with `what` and is "Internal error" to the caller.
    pub(crate) fn of(error: &moqui_lib::error::Error, what: &str) -> Self {
        match ErrorKind::of(error) {
            ErrorKind::Tarpit => {
                let seconds = retry_after_of(error).unwrap_or(60);
                Failure::Reply(
                    refusal(429, "RESOURCE_EXHAUSTED", "too many agent runs; try again later")
                        .with_header("retry-after", seconds.to_string()),
                )
            }
            ErrorKind::Unavailable => Failure::Reply(
                refusal(503, "UNAVAILABLE", "the server is busy; try again").with_header("retry-after", "5"),
            ),
            kind if is_refusal_kind(kind) => Failure::A2a(A2aError::invalid_params(client_text(error.message()))),
            _ => {
                tracing::error!("A2A {what} failed: {error}");
                Failure::A2a(A2aError::internal())
            }
        }
    }
}

/// How a binding writes a unary result or error.
pub(crate) type Wrap = Box<dyn Fn(Result<Json, Failure>) -> Reply + Send>;

/// The answer to a non-streaming send: `{task}` now when the caller asked for it at once or the task waits for no one
/// here, else after the task ends or pauses, up to `a2a@blocking-wait-seconds`, waited for on a thread of its own.
pub(crate) fn send_answer(
    factory: &Arc<ExecutionContextFactory>,
    caller: &Caller,
    params: &Json,
    wrap: Wrap,
) -> Answer {
    let ctx = match ops::Ctx::new(factory, caller) {
        Ok(ctx) => ctx,
        Err(error) => return Answer::Reply(wrap(Err(error.into()))),
    };
    let sent = match ops::send(&ctx, params) {
        Ok(sent) => sent,
        Err(failure) => return Answer::Reply(wrap(Err(failure))),
    };
    let history = sent.config.history_length;
    if ops::answers_now(&ctx, &sent) {
        let task = ops::task_json(&ctx.facade, &caller.base_url, &sent.task, history)
            .map(|task| json!({"task": task}))
            .map_err(|error| Failure::of(&error, "SendMessage"));
        return Answer::Reply(wrap(task));
    }
    let factory = Arc::clone(factory);
    let base_url = caller.base_url.clone();
    let wait = std::time::Duration::from_secs(crate::facade(&factory).conf().a2a.blocking_wait.max(1));
    let user_id = caller.user_id.clone();
    Answer::Later {
        user_id,
        finish: Box::new(move |stop: Stop<'_>| {
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            let task = ops::wait_settled(&factory, &sent.task, &base_url, wait, stop).and_then(|task| {
                let facade = crate::run::facade_of(&factory)?;
                match task {
                    Some(task) => ops::task_json(&facade, &base_url, &task, history),
                    None => Ok(Json::Null),
                }
            });
            wrap(
                task.map(|task| json!({"task": task}))
                    .map_err(|error| Failure::of(&error, "SendMessage")),
            )
        }),
    }
}

/// The answer to `CancelTask`: the run is asked to stop on the request worker, and the task comes back once it has
/// stopped (or after a short wait, as it then stands), waited for on a thread of its own.
pub(crate) fn cancel_answer(
    factory: &Arc<ExecutionContextFactory>,
    caller: &Caller,
    params: &Json,
    wrap: Wrap,
) -> Answer {
    let ctx = match ops::Ctx::new(factory, caller) {
        Ok(ctx) => ctx,
        Err(error) => return Answer::Reply(wrap(Err(error.into()))),
    };
    let task = match ops::cancel(&ctx, params) {
        Ok(task) => task,
        Err(failure) => return Answer::Reply(wrap(Err(failure))),
    };
    let factory = Arc::clone(factory);
    let base_url = caller.base_url.clone();
    Answer::Later {
        user_id: caller.user_id.clone(),
        // a cancel's wait is short (at most five seconds) and needs no stop check
        finish: Box::new(move |_stop: Stop<'_>| {
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            let task = ops::wait_canceled(&factory, &task, &base_url);
            wrap(task.map_err(|error| Failure::of(&error, "CancelTask")))
        }),
    }
}

/// The answer of a stream of `task`: its snapshot (`task`) first, then its updates from where the snapshot stands,
/// each a frame `frame` makes of a `StreamResponse`. `close_on_pause` ends the stream when the task pauses; a task
/// that has ended, or pauses as the stream starts, gets its snapshot only. It ends too when the caller's access does,
/// looked at every [`crate::run::stream::ACCESS_CHECK`].
pub(crate) fn stream_answer(
    factory: &Arc<ExecutionContextFactory>,
    caller: &Caller,
    task: ops::TaskRow,
    history: Option<usize>,
    close_on_pause: bool,
    frame: impl Fn(&Json) -> String + Send + 'static,
) -> Result<Answer, Failure> {
    let facade = crate::run::facade_of(factory).map_err(|error| Failure::of(&error, "a stream"))?;
    let first =
        ops::task_json(&facade, &caller.base_url, &task, history).map_err(|error| Failure::of(&error, "a stream"))?;
    let factory = Arc::clone(factory);
    let base_url = caller.base_url.clone();
    let access = caller.access();
    Ok(Answer::Stream {
        user_id: caller.user_id.clone(),
        write: Box::new(move |sink: Sink<'_>, stop: Stop<'_>| {
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            if !sink(Some(&frame(&json!({"task": first})))) {
                return;
            }
            // what cannot be read is followed: the reader looks again
            let waits = close_on_pause
                && crate::run::facade_of(&factory)
                    .and_then(|facade| ops::waits_for_someone(&facade, &task))
                    .unwrap_or(false);
            if task.run.state.is_terminal() || waits {
                return;
            }
            let follow = ops::Follow {
                close_on_pause,
                text: true,
                ..ops::Follow::of(&task, &base_url)
            };
            let mut emit = |response: Option<Json>| match response {
                Some(response) => sink(Some(&frame(&response))),
                None => sink(None),
            };
            let recheck = crate::run::stream::Recheck::default();
            let stop = || stop() || !recheck.stands(|| access.stands(&factory));
            if let Err(error) = ops::follow(&factory, &follow, None, &stop, &mut emit) {
                tracing::error!("the A2A stream of task {} ended on an error: {error}", task.id());
            }
        }),
    })
}

/// Whether a stream of `task` ends when it pauses: a subscriber of a task that waits for its owner's approval or hand-off,
/// for its workers or for a change, follows it through that; every other stream ends at a pause, a remote's link (an Auth pause, which waits for
/// the caller's Done or Cancel) included.
pub(crate) fn closes_on_pause(task: &ops::TaskRow) -> bool {
    !(task.run.state.is_paused()
        && matches!(
            task.run.pause_kind,
            Some(
                crate::tools::PauseKind::Approval
                    | crate::tools::PauseKind::Handoff
                    | crate::tools::PauseKind::Worker
                    | crate::tools::PauseKind::Watch
            )
        ))
}

/// The seconds a tarpit's refusal says to wait.
pub(crate) fn retry_after_of(error: &moqui_lib::error::Error) -> Option<u64> {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(found) = current {
        if let Some(seconds) = found
            .downcast_ref::<moqui_core::context::Error>()
            .and_then(moqui_core::context::Error::retry_after)
        {
            return Some(seconds);
        }
        current = found.source();
    }
    None
}
