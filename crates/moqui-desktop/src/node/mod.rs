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

//! The app's node, in one of two modes compiled into the one app (plans/archive/Mobile-Desktop.md, configurations 1 and 2): in
//! the app's own process ([`in_process`], the default), or the `moqui` binary as a supervised child ([`sidecar`]).
//! Both tell the app the same [`Event`]s, and stop the node and its Postgres when the app quits. The sidecar listens on
//! a loopback port; the node in process has no port until a person turns a listener on ([`listen_defaults`]), and
//! the window reaches it through the app scheme ([`scheme`]) with the host keeping its cookies ([`cookies`]). In
//! both the app opens the node's seal ([`unlock`]).

mod cookies;
mod in_process;
pub(crate) mod scheme;
mod sidecar;
pub(crate) mod unlock;

pub(crate) use cookies::Jar;

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the node tells the app.
pub(crate) enum Event {
    /// Listening at this address. A sidecar that restarted in place says it again.
    Started(SocketAddr),
    /// The node in process booted: its app, which the window reaches through [`scheme`].
    StartedInProcess(moqui_host::in_process::InProcess),
    /// Did not start, or a sidecar ended by itself, with the error.
    Failed(String),
    /// Stopped by itself: a termination signal, or a restart the node asked for (true).
    Stopped { restart: bool },
}

/// Where the node runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// On a thread of the app (`moqui_host::start_embedded`).
    InProcess,
    /// The `moqui` binary, a child of the app.
    Sidecar,
    /// No node here: a client of a remote server (`src/client/`, plans/archive/Mobile-Desktop.md configuration 3).
    Client,
}

/// The file in the app's config directory that keeps the mode chosen from the tray.
pub(crate) const MODE_FILE: &str = "node-mode";

/// The file in the app's config directory that says the node runs as a dev instance (`dev`): the Dev AIDE, the browser
/// terminal's command line and shells, and the rest of the dev tools (the tray's Developer tools). Without it the conf
/// says, which for a bundle is production. `MOQUI_DESKTOP_PURPOSE` (`dev`, or anything else for not) is taken first.
pub(crate) const PURPOSE_FILE: &str = "node-purpose";

/// Whether the node runs as a dev instance: `env` (`MOQUI_DESKTOP_PURPOSE`) when set, else `saved` (the purpose file).
pub(crate) fn dev_purpose(env: Option<&str>, saved: Option<&str>) -> bool {
    match env.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => text == "dev",
        None => saved.is_some_and(|text| text.trim() == "dev"),
    }
}

/// Whether this run's node is a dev instance, from `MOQUI_DESKTOP_PURPOSE` and the purpose file in `config_dir`.
pub(crate) fn dev_tools_on(config_dir: &Path) -> bool {
    let env = std::env::var("MOQUI_DESKTOP_PURPOSE").ok();
    let saved = std::fs::read_to_string(config_dir.join(PURPOSE_FILE)).ok();
    dev_purpose(env.as_deref(), saved.as_deref())
}

/// Keep whether the node runs as a dev instance, for the next start.
///
/// # Errors
///
/// Returns an error when the file cannot be written or removed.
pub(crate) fn set_dev_tools(config_dir: &Path, on: bool) -> std::io::Result<()> {
    let path = config_dir.join(PURPOSE_FILE);
    if on {
        std::fs::create_dir_all(config_dir)?;
        std::fs::write(path, "dev\n")
    } else {
        match std::fs::remove_file(path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }
}

/// `instance@purpose` by its environment name: the node's, and its backups' `moqui` (`crate::backup`).
pub(crate) const PURPOSE_PROPERTY: &str = "moqui_conf__instance__purpose";

/// The node's purpose when the dev tools are on: `instance@purpose` dev by its environment name, over the conf's, so
/// the Dev AIDE and the other `purpose="dev"` components load. Off, nothing: the conf's own purpose.
pub(crate) fn purpose_properties(dev: bool) -> Vec<(&'static str, String)> {
    if dev {
        vec![(PURPOSE_PROPERTY, "dev".to_string())]
    } else {
        Vec::new()
    }
}

/// The node's settings on every start: `user-facade/login@initial-admin-enabled` true, so the first run's /Login
/// offers the first administrator (the default conf has it off, for a server set up from its `.env`). The node is this
/// user's own, and the form goes once any account exists. Any account of the computer reaches a loopback port, so
/// `initial-admin-local` `in-process` makes only the node's own process this machine (SEC-CLI-101): in process the
/// window's requests come through the scheme, so they still are, and a listener's need the setup secret; a
/// sidecar's window is a loopback client like any other, so the app makes the secret, hands it to the sidecar in its
/// environment ([`SETUP_SECRET_ENV`]) and to its window (`bridge::node_setup_secret`). With no random source to make
/// one, a sidecar keeps the default.
pub(crate) fn setup_properties(mode: Mode) -> Vec<(&'static str, String)> {
    let mut properties = vec![(
        "moqui_conf__user_facade__login__initial_admin_enabled",
        "true".to_string(),
    )];
    if mode == Mode::InProcess || (mode == Mode::Sidecar && !setup_secret().is_empty()) {
        properties.push((
            "moqui_conf__user_facade__login__initial_admin_local",
            "in-process".to_string(),
        ));
    }
    if mode == Mode::Sidecar {
        // the sidecar serves its pages to the window itself, over plain http with no scheme to add the page's meta
        // policy: its own CSP takes upgrade-insecure-requests (SEC-CLI-105)
        properties.push((
            "moqui_conf__webapp_list__webapp__WEBROOT__csp_append",
            "upgrade-insecure-requests".to_string(),
        ));
    }
    properties
}

/// The environment name of the sidecar's setup secret (`user-facade/login@initial-admin-secret`): in its environment,
/// not its arguments, which every user of the computer sees in the process list.
pub(crate) const SETUP_SECRET_ENV: &str = "moqui_conf__user_facade__login__initial_admin_secret";

/// The setup secret of this run's sidecar: made once, kept in memory, an app password's form. Empty when the system
/// has no random source.
pub(crate) fn setup_secret() -> &'static str {
    static SECRET: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SECRET.get_or_init(|| {
        moqui_core::user::new_app_password().unwrap_or_else(|err| {
            tracing::error!("No setup secret for the sidecar's first administrator: {err}");
            String::new()
        })
    })
}

impl Mode {
    /// `sidecar`, `in-process` or `client`, as in `MOQUI_DESKTOP_NODE` and the mode file.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "sidecar" => Some(Self::Sidecar),
            "in-process" => Some(Self::InProcess),
            "client" => Some(Self::Client),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::InProcess => "in-process",
            Self::Sidecar => "sidecar",
            Self::Client => "client",
        }
    }

    /// The other node mode, which the tray's node item switches to; from the client, the node in process.
    pub(crate) fn other(self) -> Self {
        match self {
            Self::InProcess => Self::Sidecar,
            Self::Sidecar | Self::Client => Self::InProcess,
        }
    }

    /// The tray item's text.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::InProcess => "Node: in process",
            Self::Sidecar => "Node: sidecar",
            Self::Client => "Client of a server",
        }
    }

    /// The mode of this run: `env` (`MOQUI_DESKTOP_NODE`), else `saved` (the mode file), else in process. A value
    /// that is neither mode is logged and passed over.
    pub(crate) fn choose(env: Option<&str>, saved: Option<&str>) -> Self {
        for (source, text) in [("MOQUI_DESKTOP_NODE", env), (MODE_FILE, saved)] {
            let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
                continue;
            };
            match Self::parse(text) {
                Some(mode) => return mode,
                None => tracing::warn!("{source} is {text:?}, not sidecar, in-process or client; it is passed over"),
            }
        }
        Self::InProcess
    }
}

/// The mode of this run, from `MOQUI_DESKTOP_NODE` and the mode file in `config_dir` ([`Mode::choose`]).
pub(crate) fn mode_of_run(config_dir: &Path) -> Mode {
    let env = std::env::var("MOQUI_DESKTOP_NODE").ok();
    Mode::choose(env.as_deref(), saved_mode(&config_dir.join(MODE_FILE)).as_deref())
}

/// Keep the other mode than `current` in the mode file in `config_dir`, for the next start: the tray's mode item.
///
/// # Errors
///
/// Returns an error when the mode file cannot be written.
pub(crate) fn switch_mode(config_dir: &Path, current: Mode) -> std::io::Result<Mode> {
    switch_to(config_dir, current.other())
}

/// Keep `next` in the mode file in `config_dir`, for the next start: the tray's client item.
///
/// # Errors
///
/// Returns an error when the mode file cannot be written.
pub(crate) fn switch_to(config_dir: &Path, next: Mode) -> std::io::Result<Mode> {
    save_mode(&config_dir.join(MODE_FILE), next)?;
    if std::env::var_os("MOQUI_DESKTOP_NODE").is_some_and(|value| !value.is_empty()) {
        tracing::warn!("MOQUI_DESKTOP_NODE is set, and the next start takes it over the {MODE_FILE} file");
    }
    Ok(next)
}

/// The mode file's text, if it reads.
pub(crate) fn saved_mode(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Keep `mode` in the file at `path` for the next run.
///
/// # Errors
///
/// Returns an error when the file or its directory cannot be written.
pub(crate) fn save_mode(path: &Path, mode: Mode) -> std::io::Result<()> {
    path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(path, format!("{}\n", mode.as_str()))
}

/// The node, in either mode, and its start's seal prompts. [`Node::stop`] stops it and waits for it.
pub(crate) struct Node {
    run: Run,
    prompts: std::sync::Arc<unlock::Prompts>,
}

/// The TCP ports the node in process listens on now: none until a person turns a listener on (Services and ports).
static LISTENING: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());

/// The ports the node in process listens on now, for the web tabs' rule (`crate::browser::node_ports`).
pub(crate) fn listening() -> Vec<u16> {
    moqui_lib::sync::lock(&LISTENING).clone()
}

fn set_listening(ports: Vec<u16>) {
    *moqui_lib::sync::lock(&LISTENING) = ports;
}

enum Run {
    InProcess(in_process::Node),
    Sidecar(sidecar::Node),
}

impl Node {
    /// Start the node on `runtime` in `mode`, its port `port`, with `properties` beside the [`listen_properties`] (the backup's, `crate::backup::node_properties`), its seal opened
    /// by `answers`. `events` hears when it starts, fails or stops by itself, on a thread of the node's.
    ///
    /// # Errors
    ///
    /// Returns an error when the node thread, or the sidecar process, does not start.
    pub(crate) fn start(
        mode: Mode,
        runtime: PathBuf,
        port: u16,
        properties: Vec<(&'static str, String)>,
        answers: unlock::Answers,
        events: impl Fn(Event) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let prompts = answers.prompts();
        let run = match mode {
            Mode::InProcess => in_process::Node::start(runtime, port, properties, answers, events).map(Run::InProcess),
            Mode::Sidecar => sidecar::Node::start(&runtime, port, &properties, answers, events).map(Run::Sidecar),
            Mode::Client => Err(std::io::Error::other("a client of a server runs no node")),
        }?;
        Ok(Self { run, prompts })
    }

    /// Stop the node and wait until it and Postgres have stopped. A start that waits on the person for its seal is
    /// canceled first, so its boot ends.
    pub(crate) fn stop(self) {
        self.prompts.cancel();
        match self.run {
            Run::InProcess(node) => node.stop(),
            Run::Sidecar(node) => node.stop(),
        }
    }
}

/// What the node's listeners are whatever its conf says: the links' port, no redirect to https (the window's pages are
/// plain http), no cluster port (`cluster-member@listen` off, plans/archive/Runtime-Config.md §3.5; turned on, it would be
/// on loopback at a port of the kernel's choosing), and no OpenSearch (search runs on Postgres). The edge link dials
/// out, so nothing listens for it. The sidecar's HTTP listener, which its window uses, is on at `port`. The node in
/// process takes them as process properties, the sidecar as `-D name=value`. A plain HTTP request from this computer is
/// answered only for the loopback names, so a page of another site that rebinds its name to 127.0.0.1 is refused (the
/// webroot webapp's `allowed-hosts`, SEC-CLI-01). `instance@host-app` says that the app's window is a way in, whatever
/// the listeners do. Their names are environment names (plans/archive/Conf-Paths.md §1). [`listen_defaults`] are the rest.
pub(crate) fn listen_properties(mode: Mode, port: u16) -> Vec<(&'static str, String)> {
    let mut properties = vec![
        ("moqui_conf__instance__host_app", "desktop".to_string()),
        ("moqui_conf__webapp_list__webapp__WEBROOT__http_port", port.to_string()),
        (
            "moqui_conf__webapp_list__webapp__WEBROOT__https_enabled",
            "false".to_string(),
        ),
        (
            "moqui_conf__webapp_list__webapp__WEBROOT__allowed_hosts",
            "loopback".to_string(),
        ),
        ("moqui_conf__cluster_member__listen", "off".to_string()),
        ("moqui_conf__cluster_member__bind_address", "127.0.0.1".to_string()),
        ("moqui_conf__cluster_member__https_port", "0".to_string()),
        ("moqui_conf__search_facade__cluster__run", "false".to_string()),
    ];
    if mode == Mode::Sidecar {
        properties.push((
            "moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled",
            "true".to_string(),
        ));
        properties.push((
            "moqui_conf__webapp_list__webapp__WEBROOT__http_listen_port",
            port.to_string(),
        ));
    }
    properties.extend(listen_defaults(mode, port));
    properties
}

/// The listeners a person may turn on, and where they listen, on System › Conf › Services and ports: HTTPS and SSH off
/// (a server's are on, on every address), in process HTTP too, at `port`, and all of them on this computer alone until
/// their address is changed. They are the app's defaults ([`moqui_core::context::conf_env::HOST_DEFAULT`]), which what
/// is chosen there, kept in `runtime/.env`, wins over at every later start.
pub(crate) fn listen_defaults(mode: Mode, port: u16) -> Vec<(&'static str, String)> {
    let mut defaults = vec![
        (
            "moqui_conf_default__webapp_list__webapp__WEBROOT__http_bind",
            "127.0.0.1".to_string(),
        ),
        (
            "moqui_conf_default__webapp_list__webapp__WEBROOT__https_listen_enabled",
            "false".to_string(),
        ),
        ("moqui_conf_default__ssh_server__enabled", "false".to_string()),
        ("moqui_conf_default__ssh_server__host", "127.0.0.1".to_string()),
    ];
    if mode != Mode::Sidecar {
        defaults.push((
            "moqui_conf_default__webapp_list__webapp__WEBROOT__http_listen_enabled",
            "false".to_string(),
        ));
        defaults.push((
            "moqui_conf_default__webapp_list__webapp__WEBROOT__http_listen_port",
            port.to_string(),
        ));
    }
    defaults
}

/// The `moqui` binary the sidecar runs, also for `save-db` and `load-save` (`crate::backup`).
///
/// # Errors
///
/// Returns an error, which says where it looked, when there is none.
pub(crate) fn moqui_binary() -> Result<PathBuf, String> {
    sidecar::binary()
}

/// Whether the node at `address` answers `/health` ready.
pub(crate) fn answers_ready(address: SocketAddr) -> bool {
    sidecar::get_health(address).is_some_and(|response| sidecar::health_ready(&response))
}

/// The node's HTTP port: the one it had last time (`saved`) when it is still free, so the window's origin, and with it
/// what the pages keep in local storage, stays the same; otherwise a free one.
///
/// # Errors
///
/// Returns an error when no loopback port can be bound.
pub(crate) fn choose_port(saved: Option<u16>) -> std::io::Result<u16> {
    if let Some(port) = saved.filter(|port| *port != 0) {
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return Ok(port);
        }
        tracing::warn!("Port {port} of the last run is taken; the node takes another, and the pages start with empty local storage");
    }
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port())
}

/// The port in the file at `path`, written by [`save_port`].
pub(crate) fn saved_port(path: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(path).ok()?;
    let port: u16 = text.trim().parse().ok()?;
    Some(port)
}

/// Keep `port` in the file at `path` for the next run.
pub(crate) fn save_port(path: &Path, port: u16) {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, format!("{port}\n")));
    if let Err(err) = written {
        tracing::warn!("Could not keep the node's port in {}: {err}", path.display());
    }
}

/// Whether a server already answers on this runtime's configured HTTPS or HTTP port, as
/// `moqui tui` checks: two nodes on one runtime would share its Postgres. A development run on this repository's
/// runtime only.
pub(crate) fn served_on_runtime_port(runtime: &std::path::Path) -> Option<u16> {
    moqui_core::web::local_web_ports(runtime, &moqui_core::context::default_framework_dir(runtime))
        .into_iter()
        .map(|(_, port)| port)
        .find(|port| {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, *port));
            std::net::TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok()
        })
}

#[cfg(test)]
mod tests;
