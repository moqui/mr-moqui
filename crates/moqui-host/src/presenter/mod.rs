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

//! The node's side of the Assist presenter (plans/archive/Assist-Presenter.md): the browser workers this node dials
//! ([`link`], D23), the presenter sessions it owns, the `browser` tool's provider ([`moqui_llm::browser`]) and the
//! hooks of presenter runs, an MCP client's presenter (the `present` tool, [`control`]), and
//! `org.moqui.agent.PresenterServices` ([`services`]). The settings are the conf's `calls/presenter` element, read
//! when used, so a change applies to the next session.

pub(crate) mod call;
pub(crate) mod control;
pub(crate) mod direct;
pub(crate) mod link;
pub(crate) mod picture;
pub(crate) mod route;
pub(crate) mod services;

use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use moqui_core::context::{conf_env, ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;
use moqui_llm::browser::{BrowserAnswer, BrowserCommand, BrowserError, BrowserSessions};
use serde_json::{json, Value as Json};

pub(crate) const SESSION: &str = "moqui.agent.AgentPresenterSession";
pub(crate) const REQUEST: &str = "moqui.agent.AgentPresenterRequest";
pub(crate) const WORKER: &str = "moqui.agent.BrowserWorker";

/// How long a worker may take to start a session (Chromium's start, the sign-in, the first page).
const START_WAIT: Duration = Duration::from_secs(60);
/// How long a worker may take to answer a command.
pub(crate) const COMMAND_WAIT: Duration = Duration::from_secs(60);

/// `calls/presenter@name`, trimmed.
pub(crate) fn setting(name: &str) -> String {
    conf_env::setting(&format!("calls/presenter@{name}")).trim().to_string()
}

pub(crate) fn setting_number(name: &str, default: u64) -> u64 {
    setting(name).parse().unwrap_or(default)
}

/// Whether presenters may start (`calls/presenter@enabled`).
pub(crate) fn enabled() -> bool {
    setting("enabled") == "true"
}

/// The settings a session's start sends its worker.
pub(crate) struct Settings {
    pub(crate) act_preview_ms: u64,
    pub(crate) external_allow: Vec<String>,
    pub(crate) external_block: Vec<String>,
}

impl Settings {
    pub(crate) fn read() -> Self {
        let list = |name: &str| -> Vec<String> {
            setting(name)
                .split(',')
                .map(|item| item.trim().to_ascii_lowercase())
                .filter(|item| !item.is_empty())
                .collect()
        };
        Self {
            act_preview_ms: setting_number("act-preview-ms", 600),
            external_allow: list("external-allow"),
            external_block: list("external-block"),
        }
    }
}

/// The origin a test server serves on (`moqui test --serve`, on a free loopback port), noted once it is bound.
static SERVED_ORIGIN: OnceLock<String> = OnceLock::new();

/// Note the origin `moqui test --serve` serves on, which a session's browser opens when `server-url` is empty.
pub fn note_served_origin(origin: &str) {
    let _ = SERVED_ORIGIN.set(origin.trim_end_matches('/').to_string());
}

/// The origin the worker's browser opens the server at: `calls/presenter@server-url`, else the origin a test server
/// serves on, else this node's own listener on localhost (a browser on this machine), HTTPS unless that is off.
pub(crate) fn server_origin() -> String {
    let given = setting("server-url");
    if !given.is_empty() {
        return given.trim_end_matches('/').to_string();
    }
    if let Some(served) = SERVED_ORIGIN.get() {
        return served.clone();
    }
    let listen = |name: &str| {
        conf_env::setting(&format!("webapp-list/webapp[webroot]@{name}"))
            .trim()
            .to_string()
    };
    let (scheme, port, usual) = if listen("https-listen-enabled") == "false" && listen("http-listen-enabled") == "true"
    {
        ("http", listen("http-listen-port"), "8080")
    } else {
        ("https", listen("https-listen-port"), "8443")
    };
    format!("{scheme}://localhost:{}", if port.is_empty() { usual } else { &port })
}

/// The SPKI pin of the server's own leaf in `runtime/cert/localhost.crt`, which the worker's Chromium trusts beside
/// the system's roots: a development or self-signed certificate. A public certificate needs none.
pub(crate) fn server_pins(factory: &ExecutionContextFactory) -> Vec<String> {
    use base64::Engine as _;
    use rustls::pki_types::{pem::PemObject as _, CertificateDer};
    let Ok(chain) = std::fs::read(factory.runtime_dir().join("cert").join("localhost.crt")) else {
        return Vec::new();
    };
    CertificateDer::from_pem_slice(&chain)
        .ok()
        .and_then(|cert| crate::tls_pin::public_key_sha256(&cert))
        .map(|pin| vec![base64::engine::general_purpose::STANDARD.encode(pin)])
        .unwrap_or_default()
}

/// This node's id, as the call media's.
pub(crate) fn own_node(factory: &ExecutionContextFactory) -> String {
    crate::rtc::own_node(factory)
}

/// The presenter of this process.
pub(crate) struct Presenter {
    factory: Weak<ExecutionContextFactory>,
    pub(crate) links: link::Links,
}

static PRESENTER: OnceLock<Arc<Presenter>> = OnceLock::new();

/// The installed presenter, once [`install`] ran.
pub(crate) fn presenter() -> Option<Arc<Presenter>> {
    PRESENTER.get().cloned()
}

/// Install the `browser` tool's provider and the run hooks, and dial the workers (a child worker on this machine when
/// none is named) when `calls/presenter@enabled` is true. Nothing fails the boot: a worker that cannot be reached is
/// logged and dialed again.
pub fn install(factory: &Arc<ExecutionContextFactory>) {
    let presenter = Arc::new(Presenter {
        factory: Arc::downgrade(factory),
        links: link::Links::default(),
    });
    if PRESENTER.set(Arc::clone(&presenter)).is_err() {
        return;
    }
    moqui_llm::browser::install_browser_sessions(Arc::new(Provider));
    moqui_llm::picture::install_page_pictures(Arc::new(picture::Pictures));
    moqui_llm::presenter::install_presenter_hooks(Arc::new(services::Hooks));
    let on = enabled();
    moqui_core::startup::integration(
        factory,
        "Assist presenter",
        if on {
            moqui_core::startup::State::on("browser workers dialed")
        } else {
            moqui_core::startup::State::off("calls/presenter@enabled is false")
        },
    );
    if on {
        link::start(factory, &presenter);
        call::start_checks(factory);
        route::listen(factory);
    }
}

impl Presenter {
    pub(crate) fn factory(&self) -> Option<Arc<ExecutionContextFactory>> {
        self.factory.upgrade()
    }

    /// Send `message` (with an `id`) to the worker of `worker_id` and wait for its reply.
    pub(crate) fn request(&self, worker_id: &str, message: Json, wait: Duration) -> Result<Json, String> {
        let link = self
            .links
            .get(worker_id)
            .ok_or_else(|| format!("the browser worker {worker_id} is not connected to this node"))?;
        crate::edge::block_on(async move { link.request(message, wait).await }).map_err(|err| err.to_string())?
    }
}

/// The `browser` tool's provider.
struct Provider;

impl BrowserSessions for Provider {
    fn server_origin(&self) -> String {
        server_origin()
    }

    fn command(&self, run_id: &str, user_id: &str, command: &BrowserCommand) -> Result<BrowserAnswer, BrowserError> {
        let presenter = presenter().ok_or(BrowserError::NoSession)?;
        let factory = presenter.factory().ok_or(BrowserError::NoSession)?;
        let facade = factory.entity().ok_or(BrowserError::NoSession)?;
        let (session_id, session) = commanded(&factory, &facade, run_id, user_id, command)?;
        let worker = services::text(&session, "workerId");
        let message = json!({ "type": "command", "session": session_id, "command": command.to_json() });
        let reply = presenter
            .request(&worker, message, COMMAND_WAIT)
            .map_err(BrowserError::Failed)?;
        let answer = answer_of(&reply)?;
        if let BrowserCommand::Size { size } = command {
            services::note_size(
                &facade,
                &session_id,
                &format!("{}x{}x{}", size.width, size.height, size.scale),
            );
        }
        Ok(answer)
    }
}

/// The session a command of the run `run_id` (or an MCP client's hold, by its key) goes to, when it may: the request
/// is `user_id`'s and still running (a request done, cancelled or let go sends nothing, so it never drives the browser
/// beside the next one), its session is live and still directed by them (or a host approved the request as an ask), a
/// size is the hosts' leave, and this node works its browser.
pub(crate) fn commanded(
    factory: &ExecutionContextFactory,
    facade: &moqui_core::entity::EntityFacade,
    run_id: &str,
    user_id: &str,
    command: &BrowserCommand,
) -> Result<(String, moqui_core::entity::EntityValue), BrowserError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let read = |name: &str, field: &str, value: &str| {
        facade
            .find(name)
            .and_then(|find| find.eq(field, Value::string(value)).use_cache(false).one())
            .map_err(|err| BrowserError::Failed(err.to_string()))
    };
    let request = read(REQUEST, "agentRunId", run_id)?.ok_or(BrowserError::NoSession)?;
    if services::text(&request, "requestedByUserId") != user_id || services::text(&request, "statusId") != "AgpqRunning"
    {
        return Err(BrowserError::NoSession);
    }
    let session_id = services::text(&request, "presenterSessionId");
    let session = read(SESSION, "presenterSessionId", &session_id)?.ok_or(BrowserError::NoSession)?;
    match services::text(&session, "statusId").as_str() {
        "AgpnLive" => {}
        "AgpnPaused" => return Err(BrowserError::Paused),
        _ => return Err(BrowserError::NoSession),
    }
    if !direct::may_go_on(facade, &session, &request).map_err(|err| BrowserError::Failed(err.to_string()))? {
        // out of the call, or without the leave: all that they asked for ends
        if let Err(err) = services::end_requests_of(facade, &session, user_id) {
            tracing::error!("the presenter's requests of {user_id}, who no longer directs it, were not ended: {err}");
        }
        return Err(BrowserError::Refused(direct::NO_DIRECTOR.into()));
    }
    if let BrowserCommand::Size { .. } = command {
        if services::text(&session, "agentMayResize") != "Y" {
            return Err(BrowserError::Refused(
                "the hosts have not let the presenter change its size".into(),
            ));
        }
    }
    if !route::is_owner(factory, &session) {
        // a safety net: the session's runs start and resume at the node of its browser (route)
        return Err(BrowserError::Failed(
            "the presenter's browser is on another node".into(),
        ));
    }
    Ok((session_id, session))
}

/// A worker's reply as the tool's answer, or its refusal.
pub(crate) fn answer_of(reply: &Json) -> Result<BrowserAnswer, BrowserError> {
    let text = |name: &str| reply.get(name).and_then(Json::as_str).unwrap_or_default().to_string();
    if reply.get("ok").and_then(Json::as_bool) != Some(true) {
        let message = text("message");
        return Err(match text("error").as_str() {
            "refused" => BrowserError::Refused(message),
            "notFound" => BrowserError::NoSession,
            _ => BrowserError::Failed(if message.is_empty() { text("error") } else { message }),
        });
    }
    Ok(BrowserAnswer {
        text: text("text"),
        url: text("url"),
        title: text("title"),
        internal: reply.get("internal").and_then(Json::as_bool).unwrap_or(false),
        picture: picture::bytes_of(reply),
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
