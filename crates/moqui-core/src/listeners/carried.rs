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

//! The services carried on a listener that a switch of their own turns off for everyone (plans/archive/Runtime-Config.md §3.4,
//! §3.8): SSH's terminal client, SFTP, git and admin shell, and the routes of the web listeners: the sockets, DAV, git
//! over HTTP, the CI runner REST, MCP, A2A, the LLM gateway, the chat bridges' webhooks, XMPP over WebSocket and the
//! OTLP receiver. Each is listed beside its listener ([`super::rows`]) and switched by a change that names it
//! ([`super::change`], `set#Listener`'s `service`). Their switches are read from the running conf: the host reads a
//! route's on each request of it ([`SubService::on`], `moqui_host::http::carried`), answers one that is off as it
//! answers a path it does not know, and ends the open sockets and streams of one turned off.

use std::sync::Mutex;

use moqui_lib::sync::lock;

use crate::context::conf_env::switch_on;
use crate::context::ExecutionContextFactory;

/// How a service's switch reads its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// On when the value at the element `path` (no keys) and `attr` is `true`, in any case, off when it is anything else
    /// or none (SSH's, whose defaults the conf writes, and XMPP over WebSocket's, `false` by default), as the listeners'
    /// switches read. `default` is what `MoquiDefaultConf.xml` ships ([`SubService::shipped_on`]), never how an empty
    /// value reads.
    Switch {
        path: &'static str,
        attr: &'static str,
        default: bool,
    },
    /// `true` or `false` at the element `path` (no keys) and `attr`, anything else `default`
    /// ([`ExecutionContextFactory::conf_flag`]).
    Flag {
        path: &'static str,
        attr: &'static str,
        default: bool,
    },
    /// The `enabled` of the `webroot` webapp's endpoint at `path`: `true`, `false`, or `dev` (on a dev instance only),
    /// `default` when the conf gives none; any other value is off, logged once ([`crate::web::endpoint::endpoint_on`]).
    Endpoint { path: &'static str, default: &'static str },
}

impl Reading {
    /// Whether the switch is on in the running conf of `factory`: a lookup in the merged conf the factory keeps (a live
    /// override of Monitor › Settings first), with no parse of a selector.
    fn on(self, factory: &ExecutionContextFactory) -> bool {
        match self {
            Self::Switch { path, attr, .. } => switch_on(&factory.conf_setting(path, attr)),
            Self::Flag { path, attr, default } => factory.conf_flag(path, attr, default),
            Self::Endpoint { path, default } => crate::web::endpoint::endpoint_on(factory, path, default),
        }
    }

    /// How `value` reads, the conf's value or one a change writes: empty is the default.
    fn value_on(self, value: &str) -> bool {
        let value = value.trim();
        match self {
            Self::Switch { .. } => switch_on(value),
            Self::Flag { default, .. } => match value {
                "true" => true,
                "false" => false,
                _ => default,
            },
            Self::Endpoint { default, .. } => crate::web::endpoint::switch_on(
                if value.is_empty() { default } else { value },
                crate::devtools::is_dev_instance(),
            )
            .unwrap_or(false),
        }
    }

    /// Whether the switch is on as `MoquiDefaultConf.xml` ships it: a flag's or a switch's default, an endpoint's
    /// default as it reads on this server (`dev`: on a dev instance only).
    fn shipped(self) -> bool {
        match self {
            Self::Switch { default, .. } | Self::Flag { default, .. } => default,
            Self::Endpoint { default, .. } => self.value_on(default),
        }
    }

    /// The value the switch takes when the conf gives none: an endpoint's default (`dev` for `/agentws`), else empty.
    fn default_value(self) -> &'static str {
        match self {
            Self::Endpoint { default, .. } => default,
            Self::Switch { .. } | Self::Flag { .. } => "",
        }
    }
}

/// A service carried on a listener, turned off for everyone by a switch of its own (§3.4, §3.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubService {
    /// The listeners that carry it, the row it is listed under first (the web listeners' routes are HTTPS's and
    /// HTTP's both).
    pub listeners: &'static [&'static str],
    /// The name a change gives it by (`notws`), one of its own among every service.
    pub name: &'static str,
    /// Its switch's selector.
    pub selector: &'static str,
    /// What it serves, in a person's words, with its paths.
    pub title: &'static str,
    pub reading: Reading,
    /// The switch it is under, by selector, and how that one reads: off while that one is (the LLM facade for MCP, A2A
    /// and the gateway; the OTLP receiver for its gRPC services).
    pub under: Option<(&'static str, Reading)>,
    /// The values a change may write to turn it on, the usual first: `true`, and for Agent Code's socket `dev` too (on a
    /// dev instance only).
    pub on_values: &'static [&'static str],
}

impl SubService {
    /// Whether its own switch is on in the running conf: a lookup in the merged conf the factory keeps, built again by a
    /// conf reload, with no parse. A route reads it on each request.
    #[must_use]
    pub fn switched_on(&self, factory: &ExecutionContextFactory) -> bool {
        self.reading.on(factory)
    }

    /// Whether it is on: its own switch and the one it is under ([`Self::under_on`]).
    #[must_use]
    pub fn on(&self, factory: &ExecutionContextFactory) -> bool {
        self.switched_on(factory) && self.under_on(factory)
    }

    /// Whether the switch it is under is on (true with none): as the host serving `factory` said it runs, for one it
    /// reads once ([`hold_under`]: the LLM facade's, as it started), else as the running conf has it.
    #[must_use]
    pub fn under_on(&self, factory: &ExecutionContextFactory) -> bool {
        match self.under {
            None => true,
            Some((selector, reading)) => held_under(factory, selector).unwrap_or_else(|| reading.on(factory)),
        }
    }

    /// Whether the switch it is under is on in the running conf (true with none), whatever a host holds.
    #[must_use]
    pub fn under_switched_on(&self, factory: &ExecutionContextFactory) -> bool {
        self.under.is_none_or(|(_, reading)| reading.on(factory))
    }

    /// How its switch reads `value`: `dev` on a server that is no dev instance is off, and an empty value is the
    /// default.
    #[must_use]
    pub fn value_on(&self, value: &str) -> bool {
        self.reading.value_on(value)
    }

    /// Whether a change writing `asked` leaves its switch as the conf has it now (`running`): the same value, an empty
    /// one as its default, for a switch with several values that turn it on (`dev` and `true` differ though they read
    /// the same on a dev instance); otherwise the same reading.
    #[must_use]
    pub fn same_value(&self, running: &str, asked: &str) -> bool {
        if self.on_values.len() > 1 {
            let written = |value: &str| {
                let value = value.trim();
                if value.is_empty() {
                    self.reading.default_value().to_string()
                } else {
                    value.to_string()
                }
            };
            written(running) == written(asked)
        } else {
            self.value_on(running) == self.value_on(asked)
        }
    }

    /// Whether its own switch is on as the framework ships it (`MoquiDefaultConf.xml`): the member summary names a
    /// service whose switch is not ([`super::summary`]). Not [`Self::on_default`], the value written to turn it on.
    #[must_use]
    pub fn shipped_on(&self) -> bool {
        self.reading.shipped()
    }

    /// The value a change to turn it on writes when it names none: `dev` on a dev instance for a switch that takes it,
    /// else the first of [`Self::on_values`].
    #[must_use]
    pub fn on_default(&self) -> &'static str {
        if crate::devtools::is_dev_instance() && self.on_values.contains(&"dev") {
            "dev"
        } else {
            self.on_values.first().copied().unwrap_or("true")
        }
    }

    /// Whether `listener` (a row's name, in any case) carries it.
    #[must_use]
    pub fn carried_on(&self, listener: &str) -> bool {
        self.listeners.iter().any(|name| name.eq_ignore_ascii_case(listener))
    }
}

/// The web listeners, which carry every route of the app: HTTPS first, the listener a new server opens.
const WEB: &[&str] = &["HTTPS", "HTTP"];
/// The LLM facade's switch, which MCP, A2A and the gateway are under: read once, as the agent runtime is built, so the
/// host holds its state as it started ([`hold_under`]).
pub const LLM_FACADE: (&str, Reading) = (
    "llm-facade@enabled",
    Reading::Flag {
        path: "llm-facade",
        attr: "enabled",
        default: true,
    },
);
/// The OTLP receiver's switch, which its gRPC services are under.
const OTLP_RECEIVER: (&str, Reading) = (
    "telemetry/receiver@enabled",
    Reading::Flag {
        path: "telemetry/receiver",
        attr: "enabled",
        default: true,
    },
);

/// SSH's services (§3.4), each `true` by default; the `SSH_*` permissions still decide per user.
pub const SSH_TUI: SubService = ssh(
    "tui",
    "tui-enabled",
    "ssh-server@tui-enabled",
    "Terminal client and its sign-in dialog",
);
pub const SSH_SFTP: SubService = ssh("sftp", "sftp-enabled", "ssh-server@sftp-enabled", "SFTP");
pub const SSH_GIT: SubService = ssh("git", "git-enabled", "ssh-server@git-enabled", "Git over SSH");
pub const SSH_SHELL: SubService = ssh("shell", "shell-enabled", "ssh-server@shell-enabled", "Admin shell");

/// What turns most services on: `true`.
const ON: &[&str] = &["true"];

const fn ssh(name: &'static str, attr: &'static str, selector: &'static str, title: &'static str) -> SubService {
    SubService {
        listeners: &["SSH"],
        name,
        selector,
        title,
        reading: Reading::Switch {
            path: "ssh-server",
            attr,
            default: true,
        },
        under: None,
        on_values: ON,
    }
}

/// The notification socket and a call guest's socket: `endpoint[/notws]@enabled`, `true` by default.
pub const NOTWS: SubService = SubService {
    listeners: WEB,
    name: "notws",
    selector: "webapp-list/webapp[webroot]/endpoint[/notws]@enabled",
    title: "Notification socket (/notws) and call guests' socket (/callws)",
    reading: Reading::Endpoint {
        path: "/notws",
        default: "true",
    },
    under: None,
    on_values: ON,
};
/// The browser terminal: `endpoint[/termws]@enabled`, `true` by default (the `tui` feature).
pub const TERMWS: SubService = SubService {
    listeners: WEB,
    name: "termws",
    selector: "webapp-list/webapp[webroot]/endpoint[/termws]@enabled",
    title: "Browser terminal (/termws)",
    reading: Reading::Endpoint {
        path: "/termws",
        default: "true",
    },
    under: None,
    on_values: ON,
};
/// Agent Code's socket and descriptor: `endpoint[/agentws]@enabled`, `dev` by default (the `code` feature), which the
/// Agent Code services read too (`moqui_code::enabled_on`).
pub const AGENTWS: SubService = SubService {
    listeners: WEB,
    name: "agentws",
    selector: "webapp-list/webapp[webroot]/endpoint[/agentws]@enabled",
    title: "Agent Code socket (/agentws) and its descriptor",
    reading: Reading::Endpoint {
        path: "/agentws",
        default: "dev",
    },
    under: None,
    on_values: &["true", "dev"],
};
/// The DAV server: `dav-server@enabled`, `true` by default.
pub const DAV: SubService = SubService {
    listeners: WEB,
    name: "dav",
    selector: "dav-server@enabled",
    title: "DAV: WebDAV, CalDAV and CardDAV (/dav)",
    reading: Reading::Flag {
        path: "dav-server",
        attr: "enabled",
        default: true,
    },
    under: None,
    on_values: ON,
};
/// git's smart HTTP protocol and Git LFS: `git-server@http-enabled`, `true` by default (the `git` feature). Git over
/// SSH is SSH's ([`SSH_GIT`]); the CI runner REST under `/ci/runner/` is [`CI_RUNNER`].
pub const GIT_HTTP: SubService = SubService {
    listeners: WEB,
    name: "git-http",
    selector: "git-server@http-enabled",
    title: "Git over HTTP and Git LFS (/git)",
    reading: Reading::Flag {
        path: "git-server",
        attr: "http-enabled",
        default: true,
    },
    under: None,
    on_values: ON,
};
/// The CI engine's runner REST under `/ci/runner/` (docs/interfaces/Pipelines.md): `git-ci@runner-enabled`, `true` by
/// default (the `git` feature). Off, every runner's call (the built-in pipeline's too) answers as an unknown path, so
/// no job is claimed, logged or ended over it; the engine itself (`git-ci@enabled`) still queues runs.
pub const CI_RUNNER: SubService = SubService {
    listeners: WEB,
    name: "ci-runner",
    selector: "git-ci@runner-enabled",
    title: "CI runner REST (/ci/runner)",
    reading: Reading::Flag {
        path: "git-ci",
        attr: "runner-enabled",
        default: true,
    },
    under: None,
    on_values: ON,
};
/// The MCP server: `llm-facade/mcp@server-enabled`, `false` by default, under the LLM facade (the `llm` feature).
pub const MCP: SubService = SubService {
    listeners: WEB,
    name: "mcp",
    selector: "llm-facade/mcp@server-enabled",
    title: "MCP server (/mcp and its documents)",
    reading: Reading::Flag {
        path: "llm-facade/mcp",
        attr: "server-enabled",
        default: false,
    },
    under: Some(LLM_FACADE),
    on_values: ON,
};
/// The A2A server: `llm-facade/a2a@enabled`, `false` by default, under the LLM facade (the `llm` feature).
pub const A2A: SubService = SubService {
    listeners: WEB,
    name: "a2a",
    selector: "llm-facade/a2a@enabled",
    title: "A2A server (/a2a and its agent card)",
    reading: Reading::Flag {
        path: "llm-facade/a2a",
        attr: "enabled",
        default: false,
    },
    under: Some(LLM_FACADE),
    on_values: ON,
};
/// The OpenAI-compatible gateway: `llm-facade/gateway@enabled`, `false` by default, under the LLM facade (the `llm`
/// feature).
pub const GATEWAY: SubService = SubService {
    listeners: WEB,
    name: "gateway",
    selector: "llm-facade/gateway@enabled",
    title: "LLM gateway (/llm/v1)",
    reading: Reading::Flag {
        path: "llm-facade/gateway",
        attr: "enabled",
        default: false,
    },
    under: Some(LLM_FACADE),
    on_values: ON,
};
/// The chat bridges' webhooks and the files of their messages: `channels@webhooks-enabled`, `false` by default.
pub const WEBHOOKS: SubService = SubService {
    listeners: WEB,
    name: "webhooks",
    selector: "channels@webhooks-enabled",
    title: "Chat bridge webhooks (/channels)",
    reading: Reading::Flag {
        path: "channels",
        attr: "webhooks-enabled",
        default: false,
    },
    under: None,
    on_values: ON,
};
/// XMPP over WebSocket: `xmpp-server@websocket-enabled`, `false` by default (the `xmpp` feature); it serves while the
/// XMPP server runs.
pub const XMPP_WEBSOCKET: SubService = SubService {
    listeners: WEB,
    name: "xmpp-websocket",
    selector: "xmpp-server@websocket-enabled",
    title: "XMPP over WebSocket (/xmpp-websocket), while the XMPP server runs",
    reading: Reading::Switch {
        path: "xmpp-server",
        attr: "websocket-enabled",
        default: false,
    },
    under: None,
    on_values: ON,
};
/// The OTLP receiver over HTTP: `telemetry/receiver@enabled`, `true` by default (the `telemetry` feature); Monitor ›
/// Settings may override it for a while.
pub const OTLP: SubService = SubService {
    listeners: WEB,
    name: "otlp",
    selector: OTLP_RECEIVER.0,
    title: "OTLP receiver (/v1/traces, /v1/logs, /v1/metrics, /v1/annotations, /v1/recovery)",
    reading: OTLP_RECEIVER.1,
    under: None,
    on_values: ON,
};
/// The OTLP receiver over gRPC, on the HTTPS listener over HTTP/2 and on the gRPC listener's own port:
/// `telemetry/receiver@grpc-enabled`, `false` by default, under the receiver (the `grpc` feature). The gRPC listener
/// opens while it is on and its own switch is.
pub const OTLP_GRPC: SubService = SubService {
    listeners: &["HTTPS", "gRPC"],
    name: "otlp-grpc",
    selector: "telemetry/receiver@grpc-enabled",
    title: "OTLP receiver over gRPC",
    reading: Reading::Flag {
        path: "telemetry/receiver",
        attr: "grpc-enabled",
        default: false,
    },
    under: Some(OTLP_RECEIVER),
    on_values: ON,
};

/// Every service carried on a listener, SSH's first, then the web listeners' routes.
pub const SUB_SERVICES: [SubService; 17] = [
    SSH_TUI,
    SSH_SFTP,
    SSH_GIT,
    SSH_SHELL,
    NOTWS,
    TERMWS,
    AGENTWS,
    DAV,
    GIT_HTTP,
    CI_RUNNER,
    MCP,
    A2A,
    GATEWAY,
    WEBHOOKS,
    XMPP_WEBSOCKET,
    OTLP,
    OTLP_GRPC,
];

/// The service `name` (in any case) carried on `listener`.
#[must_use]
pub fn sub_service(listener: &str, name: &str) -> Option<&'static SubService> {
    SUB_SERVICES
        .iter()
        .find(|service| service.name.eq_ignore_ascii_case(name.trim()) && service.carried_on(listener.trim()))
}

/// The state of a switch a service is under that the host serving a factory reads once (the LLM facade's), as it said.
#[derive(Default)]
struct HeldUnder(Mutex<Vec<(&'static str, bool)>>);

/// Tell that the switch at `selector`, which services are under, is `on` for the host serving `factory` whatever the
/// running conf says: one it reads once (the LLM facade's `enabled`, read as its agent runtime is built), so a service
/// under it is listed as the host serves it.
pub fn hold_under(factory: &ExecutionContextFactory, selector: &'static str, on: bool) {
    let held = factory.extension(|_| HeldUnder::default());
    let mut held = lock(&held.0);
    held.retain(|(known, _)| *known != selector);
    held.push((selector, on));
}

/// The state the host serving `factory` holds for the switch at `selector` ([`hold_under`]), when it holds one.
fn held_under(factory: &ExecutionContextFactory, selector: &str) -> Option<bool> {
    factory.extension_if_present::<HeldUnder>().and_then(|held| {
        lock(&held.0)
            .iter()
            .find(|(known, _)| *known == selector)
            .map(|(_, on)| *on)
    })
}

/// The services this server's host built, by name, which it tells once its listeners start.
#[derive(Default)]
struct Built(Mutex<Option<Vec<&'static str>>>);

/// Tell which services the host serving `factory` built (its features): the rest are listed as not in this build.
pub fn set_built(factory: &ExecutionContextFactory, names: Vec<&'static str>) {
    *lock(&factory.extension(|_| Built::default()).0) = Some(names);
}

/// Whether the host serving `factory` built `service`; none when no host said (no listeners run in this process).
#[must_use]
pub fn built(factory: &ExecutionContextFactory, service: &SubService) -> Option<bool> {
    factory
        .extension_if_present::<Built>()
        .and_then(|built| lock(&built.0).as_ref().map(|names| names.contains(&service.name)))
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod tests;
