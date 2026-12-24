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

//! Who may open a command or host session, and from where (plans/archive/Terminal-Fancy.md §8). They are for a dev
//! instance (`instance@purpose` dev) and a user with the kind's permission: `SSH_SHELL` for the command line,
//! `TERMINAL_HOST` for a program on the server's operating system (D6). From the server's own machine (a loopback peer,
//! no forwarding header, the server's own loopback origin; or the Desktop app's node in process) nothing more is asked
//! of the place. From anywhere else `terminal` `remote` must be on, the request secure, and the user's sign-in recent
//! (D7). Both are asked when a session is opened and when one is attached. A command line, a host session and a thread
//! terminal also ask a browser for a sign-in in the last five minutes when they are opened, on this machine too
//! ([`check_opened`]). They take only the server's own origin, whatever `allow-origins` says. A refusal tells nothing of
//! why but a sign-in that is not recent.

use std::net::IpAddr;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::web::address::FORWARDING_HEADERS;
use moqui_core::web::origin::{request_site, SiteOrigin};
use moqui_core::web::RequestVia;

use super::session::Kind;

/// The permission of the command line, the SSH prompt's own.
pub(crate) const COMMAND_PERMISSION: &str = "SSH_SHELL";
/// The permission of host sessions.
pub(crate) const HOST_PERMISSION: &str = "TERMINAL_HOST";
const REMOTE_REAUTH_MINUTES: usize = 60;
/// How recent the sign-in is that opens a command line, a host session or a thread terminal, as `require#RecentAuth`'s.
const OPENING_MILLIS: i64 = 5 * 60_000;

/// Where a request came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The server's own machine, or the Desktop app's node in process.
    Local,
    /// Anywhere else: a LAN, a VPN, the edge node, a tunnel tool or a proxy on this machine.
    Remote {
        /// Over HTTPS: this server's TLS, a believed proxy's https, or the edge link's.
        secure: bool,
        /// Through the edge node.
        via_edge: bool,
    },
}

/// What a request says about where it came from.
#[derive(Clone, Debug, Default)]
pub(crate) struct Facts {
    /// The socket's peer.
    pub peer: Option<IpAddr>,
    pub via: RequestVia,
    /// A forwarding header is there.
    pub forwarded: bool,
    pub https: bool,
    /// The request's own origin: its scheme, its Host and its port.
    pub site: Option<SiteOrigin>,
    /// Its `Origin` header.
    pub origin: Option<String>,
    /// The client's address, for the audit.
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    pub client_ip: String,
    /// An SSH connection: no origin to check, and encrypted.
    pub ssh: bool,
    /// Signed in by a device's login key (the Desktop and Mobile apps' host, §12), which sends no `Origin`: a page of
    /// another site cannot send the key.
    pub device_key: bool,
}

/// Whether `host` names this machine: `localhost`, a name under `.localhost`, or a loopback address.
fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.to_canonical().is_loopback())
}

impl Facts {
    /// The facts of a request, from its peer, how it came, its headers and whether it is https. `header` gives a
    /// header by its lowercase name; `client_header` is the conf's client address header, a forwarding header too.
    pub fn of<'a>(
        peer: Option<IpAddr>,
        via: RequestVia,
        https: bool,
        client_header: &str,
        client_ip: String,
        header: impl Fn(&str) -> Option<&'a str>,
    ) -> Self {
        // a header a proxy in front sets: the request did not come straight from this machine
        let forwarded = FORWARDING_HEADERS.iter().any(|name| header(name).is_some())
            || (!client_header.is_empty() && header(&client_header.to_ascii_lowercase()).is_some());
        Self {
            peer,
            via,
            forwarded,
            https,
            // a local request has no proxy to believe; a remote one through a proxy is checked by its origin below
            site: request_site(https, false, header("host"), None, None),
            origin: header("origin").map(str::to_string),
            client_ip,
            ssh: false,
            device_key: header("login_key").is_some_and(|key| !key.is_empty()),
        }
    }

    /// The facts of an SSH connection from `peer`, through an edge node's tunnel when `via_edge` (then `peer` is the
    /// address the edge node names, never this machine).
    #[cfg_attr(not(all(feature = "ssh", feature = "devtools", unix)), allow(dead_code))]
    pub fn over_ssh(peer: IpAddr, via_edge: bool) -> Self {
        Self {
            peer: Some(peer),
            via: if via_edge { RequestVia::Edge } else { RequestVia::Direct },
            https: true,
            client_ip: peer.to_string(),
            ssh: true,
            ..Self::default()
        }
    }

    /// The facts of the screen request on this thread, for a transition's service.
    pub fn of_current_request() -> Self {
        let Some(request) = moqui_core::web::current_request() else {
            return Self::default();
        };
        let addressing = moqui_core::web::client_addressing();
        Self::of(
            request.peer_ip.trim().parse().ok(),
            request.via,
            request.https,
            addressing.header(),
            moqui_core::web::client_ip(&request),
            |name| request.header(name),
        )
    }

    /// The facts of a same-origin GET, which carries no `Origin`: taken as the request's own. For what is offered only;
    /// opening and attaching carry their origin. A device key's request carries none at all and is placed by its peer
    /// alone (never local), so it is left as it is: what is offered to an app is what it may open.
    pub fn listing(mut self) -> Self {
        if self.origin.is_none() && !self.device_key {
            self.origin = self
                .site
                .as_ref()
                .map(|site| match site.host.contains(':') && !site.host.starts_with('[') {
                    true => format!("{}://[{}]:{}", site.scheme, site.host, site.port),
                    false => format!("{}://{}:{}", site.scheme, site.host, site.port),
                });
        }
        self
    }

    /// Whether the `Origin` is the request's own: the same scheme, host and port.
    pub fn own_origin(&self) -> bool {
        match (&self.origin, &self.site) {
            (Some(origin), Some(site)) => SiteOrigin::parse(origin).as_ref() == Some(site),
            _ => false,
        }
    }

    /// A request straight from this machine: a loopback peer on one of this server's own listeners, through no proxy
    /// and no edge node, whatever its origin. A program in a session's shell, with that session's token, is one
    /// (plans/archive/Terminal-Fancy2.md §4.3); it sends no `Origin`, and a page of another site cannot send the token's header.
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    pub fn loopback_direct(&self) -> bool {
        self.via == RequestVia::InProcess
            || (self.via == RequestVia::Direct
                && !self.forwarded
                && self.peer.is_some_and(|peer| crate::local_peer(peer, self.via)))
    }

    pub fn place(&self) -> Place {
        if self.via == RequestVia::InProcess {
            return Place::Local;
        }
        // a loopback address an edge node names is not this machine (SEC-CLU-01)
        let loopback_peer = self.peer.is_some_and(|peer| crate::local_peer(peer, self.via));
        if self.ssh {
            return if loopback_peer {
                Place::Local
            } else {
                Place::Remote {
                    secure: true,
                    via_edge: self.via == RequestVia::Edge,
                }
            };
        }
        let loopback_site = self.site.as_ref().is_some_and(|site| is_loopback_host(&site.host));
        if loopback_peer && !self.forwarded && self.via == RequestVia::Direct && self.own_origin() && loopback_site {
            return Place::Local;
        }
        Place::Remote {
            secure: self.https,
            via_edge: self.via == RequestVia::Edge,
        }
    }
}

/// Why a command or host session is not opened or attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Not here, for this user, from this place: nothing tells which.
    NotAvailable,
    /// Sign in again first.
    ReauthRequired,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotAvailable => super::services::NOT_AVAILABLE,
            Self::ReauthRequired => "reauthRequired",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::NotAvailable => "That terminal is not available here",
            Self::ReauthRequired => "Confirm it is you: sign in again to open this terminal",
        }
    }
}

/// The conf's say on command and host sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Switches {
    pub command: bool,
    pub host: bool,
    /// A crate gave a policy for thread terminals (plans/archive/Terminal-Fancy2.md D9).
    pub thread: bool,
    /// `terminal` `remote`: from anywhere but this machine.
    pub remote: bool,
    /// How recent a remote session's sign-in must be.
    pub reauth_millis: i64,
}

impl Switches {
    pub fn of(factory: &ExecutionContextFactory) -> Self {
        let minutes = super::terminal_number(factory, "remote-reauth-minutes", REMOTE_REAUTH_MINUTES);
        Self {
            command: switched_on(factory, "command-line"),
            host: switched_on(factory, "host-sessions"),
            thread: !moqui_core::terminal::policies(factory).is_empty(),
            remote: factory.conf_flag("terminal", "remote", false),
            reauth_millis: i64::try_from(minutes).unwrap_or(60) * 60_000,
        }
    }
}

/// A switch of the conf: `dev` (the default) on a dev instance only, `true` on, `false` off. Any other value is off, an
/// error logged once, so a typo never opens the command line or host sessions; `true` on a production instance is
/// logged as a warning once (SEC-FIL-65).
fn switched_on(factory: &ExecutionContextFactory, name: &str) -> bool {
    let value = factory.conf_setting_if_set("terminal", name);
    let value = value.as_deref().map(str::trim);
    match value {
        Some("dev" | "true" | "false") | None => {}
        Some(other) => note_once(name, other, || {
            tracing::error!(
                "terminal {name}=\"{other}\" is not dev, true or false: it is off (the command line and host sessions \
                 open only by one of those)"
            );
        }),
    }
    if value == Some("true") && moqui_core::web::is_production() {
        note_once(name, "true", || {
            tracing::warn!(
                "terminal {name}=\"true\" on a production instance: it is on, for every holder of its permission"
            );
        });
    }
    switch_on(value, moqui_core::devtools::is_dev_instance())
}

/// [`switched_on`] of a value: `dev` and none on a dev instance only, `true` on, anything else off.
fn switch_on(value: Option<&str>, dev_instance: bool) -> bool {
    match value {
        None | Some("dev") => dev_instance,
        Some("true") => true,
        Some(_) => false,
    }
}

/// Run `log` the first time switch `name` is read with `value`, so a request's check does not fill the log.
fn note_once(name: &str, value: &str, log: impl FnOnce()) {
    static NOTED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::LazyLock::new(Default::default);
    if moqui_lib::sync::lock(&NOTED).insert(format!("{name}={value}")) {
        log();
    }
}

/// Whether this build carries `kind` (D15): the command line and host sessions only with the dev tools, and a host
/// session only on a Unix server.
fn built_with(kind: Kind) -> bool {
    match kind {
        Kind::Apps => true,
        Kind::Command => cfg!(feature = "devtools"),
        Kind::Host | Kind::Thread => cfg!(all(feature = "devtools", unix)),
    }
}

/// The kinds this user may open from where `facts` say: what get#TerminalOptions offers.
pub(crate) fn offered(switches: Switches, facts: &Facts, permitted: &dyn Fn(&str) -> bool) -> Vec<Kind> {
    [Kind::Apps, Kind::Command, Kind::Host]
        .into_iter()
        // a sign-in that is not recent is asked for when the session is opened, so it does not hide the kind
        .filter(|kind| {
            !matches!(
                check(switches, *kind, facts, permitted, &|_| true),
                Err(Refusal::NotAvailable)
            )
        })
        .collect()
}

/// Whether `kind` is open to this user at all, wherever they are: built, switched on by the conf, and the user holds
/// its permission.
fn open_to(switches: Switches, kind: Kind, permitted: &dyn Fn(&str) -> bool) -> Result<(), Refusal> {
    // a thread terminal's own rule is its policy's, asked when it is opened (plans/archive/Terminal-Fancy2.md D9)
    let (permission, on) = match kind {
        Kind::Apps => return Ok(()),
        Kind::Command => (Some(COMMAND_PERMISSION), switches.command),
        Kind::Host => (Some(HOST_PERMISSION), switches.host),
        Kind::Thread => (None, switches.thread),
    };
    if !built_with(kind) || !on || permission.is_some_and(|permission| !permitted(permission)) {
        return Err(Refusal::NotAvailable);
    }
    Ok(())
}

/// Whether `username` may go on with an open session of `kind`, asked at each [`crate::recheck`]: the kind is still switched on, and the user still holds
/// its permission and an open account (ASVS 8.3.2). For a request worker, with nobody signed in.
///
/// # Errors
///
/// Returns a storage error, which a caller does not take for a change.
pub(crate) fn still_open_to(
    factory: &ExecutionContextFactory,
    kind: Kind,
    username: &str,
) -> Result<bool, moqui_core::context::Error> {
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let facade = factory
        .entity()
        .ok_or_else(|| moqui_core::context::Error::new("the entity facade is not installed"))?;
    let Some(account) = moqui_core::user::canonical::find_account(&facade, username, false)? else {
        return Ok(false);
    };
    let user_id = account
        .get("userId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    if moqui_core::user::user_account_closed(&user_id)? {
        return Ok(false);
    }
    // a permission that could not be read is an error of this check, not one the user lacks
    let failed = std::cell::Cell::new(None);
    let permitted = |permission: &str| {
        moqui_core::user::user_has_permission(&user_id, permission).unwrap_or_else(|err| {
            failed.set(Some(err));
            false
        })
    };
    let open = open_to(Switches::of(factory), kind, &permitted).is_ok();
    failed.take().map_or(Ok(open), Err)
}

/// May a chat command run one of the command line's commands (plans/archive/Chat-Mesh.md §4.5)? The prompt's own gates
/// for the user: a build with the dev tools, `terminal@command-line` on, and `SSH_SHELL`. [`check`]'s place and origin
/// rules are asked of the request the message was sent in, when it is sent (`command::chat`'s `place`), since the line
/// runs later on a worker with no request; from a bridge the line also needs an unlocked admin session (§4.6).
// used by `command::chat`, which is built with the dev tools and the terminal client, as this module is
#[cfg_attr(not(all(feature = "devtools", feature = "tui")), allow(dead_code))]
pub(crate) fn check_chat(switches: Switches, permitted: &dyn Fn(&str) -> bool) -> Result<(), Refusal> {
    open_to(switches, Kind::Command, permitted)
}

/// May a session of `kind` be opened or attached, from where `facts` say? `permitted` answers a permission of the
/// user, and `recent` whether their sign-in is within the millis given.
pub(crate) fn check(
    switches: Switches,
    kind: Kind,
    facts: &Facts,
    permitted: &dyn Fn(&str) -> bool,
    recent: &dyn Fn(i64) -> bool,
) -> Result<(), Refusal> {
    open_to(switches, kind, permitted)?;
    if kind == Kind::Apps {
        return Ok(());
    }
    // the server's own origin only, whatever allow-origins says (§8.3); the node in process has its own
    let keyed = facts.device_key && facts.origin.is_none();
    if !facts.ssh && !keyed && facts.via != RequestVia::InProcess && !facts.own_origin() {
        return Err(Refusal::NotAvailable);
    }
    match facts.place() {
        Place::Local => Ok(()),
        Place::Remote { secure, .. } => {
            if !switches.remote || !secure {
                return Err(Refusal::NotAvailable);
            }
            if !recent(switches.reauth_millis) {
                return Err(Refusal::ReauthRequired);
            }
            Ok(())
        }
    }
}

/// The rule of what runs code on the server (the command line's `js`, Moqui Java's Groovy shell; a host session's or a
/// thread terminal's program), after [`check`]: the web session that opens one, attaches to it, types into it or sends it
/// a line by chat has opened one after a recent sign-in, or its sign-in is recent, which opens them
/// (docs/security/Recent-Auth.md). They stay open while one is used, so a person at work is not asked again. An SSH
/// connection's own sign-in opened its command line and what that runs, and the Desktop app's node in process is its
/// user's own program: neither is asked. `recent` is [`check`]'s.
pub(crate) fn check_opened(kind: Kind, facts: &Facts, recent: &dyn Fn(i64) -> bool) -> Result<(), Refusal> {
    let shell = moqui_core::service::OpenedTool::Shell;
    if kind == Kind::Apps || facts.ssh || facts.via == RequestVia::InProcess || shell.is_open() {
        return Ok(());
    }
    if !recent(OPENING_MILLIS) {
        return Err(Refusal::ReauthRequired);
    }
    shell.open();
    Ok(())
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
