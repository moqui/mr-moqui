//! The listen ports a server will bind, checked once the conf properties are final and before the framework is built,
//! so a port another process holds is found before the database opens. Each busy port is named with the process
//! holding it when this user can see it (`/proc` on Linux, `lsof` elsewhere).
//!
//! The same list names the listeners of the startup report (`crate::startup_report`). Every port is optional since the
//! cluster port became so (plans/archive/Runtime-Config.md §3.5, §6): a busy one is warned about and the start goes on. HTTP,
//! HTTPS, SSH and the cluster port, live (§3.3, §3.4, §3.5), try their bind anyway when they open and record it Failed,
//! naming the holder, and try it again while it fails; the rest (gRPC, SMTP, call media, TURN, SIP, XMPP, the edge
//! tunnels) ask [`busy`] or [`busy_ports`] at the start and record it skipped instead of trying the port again (those
//! whose ports each open on their own only when every port, or call media's media port, was busy). A target marked required
//! would stop the start on a busy port; no listener's is now.

// Without a server boot only the busy list is read (by the optional listeners that are built).
#![cfg_attr(
    not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))),
    allow(dead_code)
)]

use std::net::{SocketAddr, TcpListener, ToSocketAddrs, UdpSocket};
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
use std::sync::Arc;
use std::sync::Mutex;

use moqui_lib::error::Error;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
use moqui_lib::node::MNode;
use moqui_lib::sync::lock;

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
use crate::ListenBind;

/// The transport a listener binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Proto {
    Tcp,
    Udp,
}

/// One port of a listener: the listener's name in the startup report, the property that sets the port, and the host,
/// port and transport it binds.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) listener: &'static str,
    pub(crate) property: &'static str,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) proto: Proto,
    /// A busy port stops the start; else the listener is left out.
    pub(crate) required: bool,
}

impl Target {
    /// A port of an optional listener.
    pub(crate) fn optional(
        listener: &'static str,
        property: &'static str,
        host: impl ToString,
        port: u16,
        proto: Proto,
    ) -> Self {
        Self {
            listener,
            property,
            host: host.to_string(),
            port,
            proto,
            required: false,
        }
    }

    /// `HTTP 8080`, `Call media 10000/udp`.
    fn label(&self) -> String {
        match self.proto {
            Proto::Tcp => format!("{} {}", self.listener, self.port),
            Proto::Udp => format!("{} {}/udp", self.listener, self.port),
        }
    }
}

/// A process listening on a port.
#[derive(Debug, PartialEq, Eq)]
struct Holder {
    pid: u32,
    name: String,
    exe: Option<std::path::PathBuf>,
}

/// The live listeners that try a port busy at the check anyway, recording it Failed and trying it again later
/// (plans/archive/Runtime-Config.md §3.3, §3.4, §3.5): not left out as skipped.
const TRIED_ANYWAY: [&str; 4] = ["HTTP", "HTTPS", "SSH", "Cluster"];

/// The live listeners of several ports each opened on its own: one busy at the check leaves the others to open, and
/// the listener tries it again later; it is left out only when all its ports are busy ([`busy_ports`]).
const PER_PORT: [&str; 2] = ["XMPP", "TURN"];

/// The live listeners of several ports each opened on its own whose engine is the process's one, so a port that did
/// not open is tried again only when the listener starts again (plans/archive/Runtime-Config.md RC8): the SIP engine, left out
/// only when all its ports are busy, and call media, left out only when its media port is (its ICE-TCP port is
/// optional).
const PER_PORT_ONCE: [&str; 2] = ["Call media", "SIP"];

/// The optional listeners whose port was busy at the last check, with the port.
static BUSY: Mutex<Vec<(&'static str, u16)>> = Mutex::new(Vec::new());

/// The ports of `listener` busy at the start check: a listener whose ports open each on its own is left out only when
/// all of them are (the XMPP server's two client ports, TURN's and SIP's), or call media only when its media port is.
#[cfg_attr(not(any(feature = "xmpp", feature = "rtc")), allow(dead_code))]
pub(crate) fn busy_ports(listener: &str) -> Vec<u16> {
    lock(&BUSY)
        .iter()
        .filter(|(name, _)| *name == listener)
        .map(|(_, port)| *port)
        .collect()
}

/// Why `listener` is left out, when one of its ports was busy at the start check: its start records this as skipped
/// and does not bind.
#[cfg_attr(
    not(any(feature = "grpc", feature = "inbound-smtp", feature = "edge")),
    allow(dead_code)
)]
pub(crate) fn busy(listener: &str) -> Option<String> {
    lock(&BUSY)
        .iter()
        .find(|(name, _)| *name == listener)
        .map(|(_, port)| format!("port {port} was busy at the start check"))
}

/// The [`moqui_core::context::BootOptions::before_init`] hook for a server that will listen on `bind`.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
pub(crate) fn hook(bind: ListenBind) -> moqui_core::context::BeforeInit {
    // The message alone: a converted error keeps itself as its source and prints twice.
    let plain = |err: Error| moqui_core::context::Error::new(err.message());
    Arc::new(move |conf: &MNode| {
        let targets = targets(&bind, conf).map_err(plain)?;
        *lock(&BUSY) = check(&targets).map_err(plain)?;
        Ok(())
    })
}

/// An attribute of the merged conf by element path (`telemetry/receiver`), expanded and trimmed, as
/// `ExecutionContextFactory::conf_setting` reads it once the factory is built.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn conf_setting(conf: &MNode, path: &str, name: &str) -> String {
    let mut node = Some(conf.clone());
    for step in path.split('/') {
        node = node.and_then(|node| node.first_named(step));
    }
    node.and_then(|node| node.attribute(name))
        .map(|raw| raw.trim().to_string())
        .unwrap_or_default()
}

/// Every listener's ports, resolved as each listener resolves its own, each optional: those that are configured, HTTP,
/// HTTPS, the cluster port and SSH (from the merged `conf`, so not while `ssh-server` `enabled` is not true, nor while
/// `cluster-member@listen` is not `on`) among them. A web, cluster or SSH setting that does not parse is left to its
/// listener's row. The on-demand ranges (TURN relays, SIP RTP legs) are not here.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[cfg_attr(not(feature = "ssh"), allow(unused_variables))]
fn targets(bind: &ListenBind, conf: &MNode) -> Result<Vec<Target>, Error> {
    let mut targets = Vec::new();
    // a node reached in process only has no HTTP, HTTPS, cluster or gRPC port
    let webroot = |name: &str| {
        moqui_core::context::conf_env::conf_attribute(
            conf,
            &format!("{}@{name}", moqui_core::context::conf_env::WEBROOT),
        )
    };
    let http = match crate::listen_address(bind, &webroot) {
        Ok(http) => http,
        Err(err) => {
            tracing::warn!("The web listeners' ports are not checked: {err}");
            None
        }
    };
    #[cfg_attr(not(feature = "grpc"), allow(unused_variables))]
    let mut https = false;
    if let Some(http) = http {
        if let Some(port) = http.http_port {
            targets.push(Target::optional("HTTP", "http-listen-port", http.ip, port, Proto::Tcp));
        }
        match crate::tls::planned_port(&crate::tls::Listen::of(&webroot)) {
            Ok(Some(port)) => {
                https = true;
                targets.push(Target::optional(
                    "HTTPS",
                    "https-listen-port",
                    http.ip,
                    port,
                    Proto::Tcp,
                ));
            }
            Ok(None) => {}
            Err(err) => tracing::warn!("The HTTPS port is not checked: {err}"),
        }
    }
    // the cluster port, live (plans/archive/Runtime-Config.md §3.5): checked only under cluster-member@listen="on", the one
    // mode that opens it at every start; under auto it opens once another member is live (a lone server would be
    // warned of a busy 8444 at every boot for a port it does not open), and a bind that fails then says so on its row
    if !matches!(bind, ListenBind::None) {
        let cluster =
            |name: &str| moqui_core::context::conf_env::conf_attribute(conf, &format!("cluster-member@{name}"));
        if cluster("listen") == "on" {
            let ip = crate::cluster_edge::bind_address(&cluster("bind-address"));
            let port = crate::cluster_edge::listen_port(&cluster("https-port"));
            if let (Ok(ip), Ok(port)) = (ip, port) {
                targets.push(Target::optional(
                    "Cluster",
                    "cluster-member@https-port",
                    ip,
                    port,
                    Proto::Tcp,
                ));
            }
        }
    }
    // SSH, live, is tried anyway as HTTP and HTTPS are (plans/archive/Runtime-Config.md §3.4); a port that is not one is
    // left to its row
    #[cfg(feature = "ssh")]
    if let Ok(Some((host, port))) = crate::ssh::server::listen_target(conf) {
        targets.push(Target::optional("SSH", "ssh-server@port", host, port, Proto::Tcp));
    }
    // the optional listeners: a setting that does not parse is left to the listener's own start to report
    #[cfg(feature = "grpc")]
    if let Some(http) = http {
        let setting = |path: &str, name: &str| conf_setting(conf, path, name);
        if let Some(address) = crate::grpc_listen::bind_address_by(&setting, &webroot, http.ip, https, false) {
            targets.push(Target::optional(
                crate::grpc_listen::LISTENER,
                "grpc-listen-port",
                address.ip(),
                address.port(),
                Proto::Tcp,
            ));
        }
    }
    #[cfg(feature = "inbound-smtp")]
    if let Ok(Some((host, port))) = crate::smtp::listen_target_by(&|name| conf_setting(conf, "smtp-server", name)) {
        targets.push(Target::optional(
            crate::smtp::LISTENER,
            "smtp-server@listen-port",
            host,
            port,
            Proto::Tcp,
        ));
    }
    // the comms listeners, by the merged conf as SSH and SMTP are read
    #[cfg(feature = "rtc")]
    targets.extend(crate::rtc::listen_targets(conf));
    #[cfg(feature = "sip")]
    targets.extend(crate::sip::listen_targets(conf));
    #[cfg(feature = "xmpp")]
    targets.extend(crate::xmpp::listen_targets(conf));
    #[cfg(feature = "edge")]
    targets.extend(crate::edge_link::tunnel_targets());
    Ok(targets)
}

/// Bind each target and let it go. Every busy required port is in the one error; a busy optional one is a WARN, and
/// its listener and port are returned for [`BUSY`]. Port 0 is ephemeral and always free.
fn check(targets: &[Target]) -> Result<Vec<(&'static str, u16)>, Error> {
    let mut busy_required = Vec::new();
    let mut busy_optional = Vec::new();
    let mut free = Vec::new();
    for target in targets {
        if target.port == 0 {
            continue;
        }
        let Err(err) = bind(&target.host, target.port, target.proto) else {
            free.push(target);
            continue;
        };
        let text = explain(target, &err);
        if target.required {
            busy_required.push(text);
        } else if TRIED_ANYWAY.contains(&target.listener) {
            tracing::warn!(
                "Port {text}; {} tries it when it opens, and says on its row that it failed while the port is held",
                target.listener
            );
        } else if PER_PORT.contains(&target.listener) {
            tracing::warn!(
                "Port {text}; {} opens its other ports, and tries this one when it opens and again later",
                target.listener
            );
            busy_optional.push((target.listener, target.port));
        } else if PER_PORT_ONCE.contains(&target.listener) {
            tracing::warn!(
                "Port {text}; {} opens its other ports, and tries this one when it opens and each time it starts again",
                target.listener
            );
            busy_optional.push((target.listener, target.port));
        } else {
            tracing::warn!("Port {text}; {} will not start", target.listener);
            busy_optional.push((target.listener, target.port));
        }
    }
    if !busy_required.is_empty() {
        return Err(Error::new(format!(
            "Ports not available, not starting: {}",
            busy_required.join("; ")
        )));
    }
    // a listener left out has none of its ports in the list, though some of them were free
    let free: Vec<String> = free
        .into_iter()
        .filter(|target| !busy_optional.iter().any(|(listener, _)| *listener == target.listener))
        .map(Target::label)
        .collect();
    if !free.is_empty() {
        tracing::info!("Ports checked free: {}", free.join(", "));
    }
    Ok(busy_optional)
}

/// Bind `target` and let it go, as the start check does for each port: the pre-check of a listener turned on while the
/// server runs (plans/archive/Runtime-Config.md §3.6), with the busy port explained ([`explain`]). Port 0 is always free.
// the listener services call it from RC4 on (plans/archive/Runtime-Config.md §8.1)
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn check_one(target: &Target) -> Result<(), String> {
    if target.port == 0 {
        return Ok(());
    }
    bind(&target.host, target.port, target.proto).map_err(|err| explain(target, &err))
}

/// Why `target` could not bind: `8080 (http-listen-port) on 0.0.0.0: <err>, held by pid 12 name (exe)`, the port,
/// the property that sets it, the host, the error and the processes holding it when this user can see them. The start
/// check and the listener registry's failed binds say the same.
pub(crate) fn explain(target: &Target, err: &std::io::Error) -> String {
    format!(
        "{}{} ({}) on {}: {err}{}",
        target.port,
        if target.proto == Proto::Udp { "/udp" } else { "" },
        target.property,
        target.host,
        holder_text(target.port, target.proto)
    )
}

fn bind(host: &str, port: u16, proto: Proto) -> std::io::Result<()> {
    let addresses: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    match proto {
        Proto::Tcp => TcpListener::bind(&addresses[..]).map(drop),
        Proto::Udp => UdpSocket::bind(&addresses[..]).map(drop),
    }
}

/// `, held by pid 12 name (exe)` for each process found, else what is known of the holder.
fn holder_text(port: u16, proto: Proto) -> String {
    let lookup = holders(port, proto);
    if !lookup.holders.is_empty() {
        let each: Vec<String> = lookup
            .holders
            .iter()
            .map(|holder| match &holder.exe {
                Some(exe) => format!("pid {} {} ({})", holder.pid, holder.name, exe.display()),
                None => format!("pid {} {}", holder.pid, holder.name),
            })
            .collect();
        return format!(", held by {}", each.join(", "));
    }
    match lookup.uids.first() {
        Some(uid) => format!(", held by a process of uid {uid} this user cannot see"),
        None => String::new(),
    }
}

#[derive(Default)]
struct Lookup {
    holders: Vec<Holder>,
    /// Owners of the listening sockets, for a holder this user cannot see.
    uids: Vec<u32>,
}

#[cfg(target_os = "linux")]
fn holders(port: u16, proto: Proto) -> Lookup {
    let mut sockets = Vec::new();
    let tables = match proto {
        Proto::Tcp => ["/proc/net/tcp", "/proc/net/tcp6"],
        Proto::Udp => ["/proc/net/udp", "/proc/net/udp6"],
    };
    for table in tables {
        if let Ok(text) = std::fs::read_to_string(table) {
            sockets.extend(listening_sockets(&text, port, proto));
        }
    }
    if sockets.is_empty() {
        return Lookup::default();
    }
    let mut lookup = Lookup {
        holders: Vec::new(),
        uids: sockets.iter().map(|socket| socket.uid).collect(),
    };
    lookup.uids.sort_unstable();
    lookup.uids.dedup();
    let links: Vec<String> = sockets
        .iter()
        .map(|socket| format!("socket:[{}]", socket.inode))
        .collect();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return lookup;
    };
    for entry in procs.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(fds) = std::fs::read_dir(entry.path().join("fd")) else {
            continue;
        };
        let holds = fds.flatten().any(|fd| {
            std::fs::read_link(fd.path())
                .is_ok_and(|target| links.iter().any(|link| target.as_os_str() == link.as_str()))
        });
        if holds {
            let name = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
            lookup.holders.push(Holder {
                pid,
                name: name.trim().to_string(),
                exe: std::fs::read_link(entry.path().join("exe")).ok(),
            });
        }
    }
    lookup
}

#[cfg(all(unix, not(target_os = "linux")))]
fn holders(port: u16, proto: Proto) -> Lookup {
    let args = match proto {
        Proto::Tcp => vec![
            "-nP".to_string(),
            format!("-iTCP:{port}"),
            "-sTCP:LISTEN".to_string(),
            "-Fpc".to_string(),
        ],
        Proto::Udp => vec!["-nP".to_string(), format!("-iUDP:{port}"), "-Fpc".to_string()],
    };
    let output = std::process::Command::new("lsof")
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match output {
        Ok(output) => Lookup {
            holders: lsof_holders(&String::from_utf8_lossy(&output.stdout)),
            uids: Vec::new(),
        },
        Err(_) => Lookup::default(),
    }
}

#[cfg(not(unix))]
fn holders(_port: u16, _proto: Proto) -> Lookup {
    Lookup::default()
}

/// A LISTEN row of `/proc/net/tcp` or `/proc/net/tcp6`, or a bound row of `/proc/net/udp` or `/proc/net/udp6`.
#[derive(Debug, PartialEq, Eq)]
struct Socket {
    uid: u32,
    inode: u64,
}

/// The rows of a `/proc/net/tcp` table in state LISTEN (`0A`) on `port`, or of a `/proc/net/udp` table in state
/// UNCONN (`07`, a bound socket). Columns: `sl local rem st tx:rx tr:tm retrnsmt uid timeout inode`, with the local port
/// in hex after the colon.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn listening_sockets(text: &str, port: u16, proto: Proto) -> Vec<Socket> {
    let state = match proto {
        Proto::Tcp => "0A",
        Proto::Udp => "07",
    };
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let columns: Vec<&str> = line.split_whitespace().collect();
            let (_, local_port) = columns.get(1)?.rsplit_once(':')?;
            if *columns.get(3)? != state || u16::from_str_radix(local_port, 16).ok()? != port {
                return None;
            }
            Some(Socket {
                uid: columns.get(7)?.parse().ok()?,
                inode: columns.get(9)?.parse().ok()?,
            })
        })
        .filter(|socket| socket.inode != 0)
        .collect()
}

/// The processes in `lsof -F pc` output: a `p<pid>` line, then its `c<command>` line.
/// Used on Unix other than Linux. Linux reads `/proc`, and Windows has no `lsof`.
#[cfg_attr(not(all(unix, not(target_os = "linux"))), allow(dead_code))]
fn lsof_holders(text: &str) -> Vec<Holder> {
    let mut holders: Vec<Holder> = Vec::new();
    for line in text.lines() {
        if let Some(pid) = line.strip_prefix('p').and_then(|pid| pid.parse().ok()) {
            holders.push(Holder {
                pid,
                name: String::new(),
                exe: None,
            });
        } else if let (Some(name), Some(holder)) = (line.strip_prefix('c'), holders.last_mut()) {
            holder.name = name.to_string();
        }
    }
    holders
}

#[cfg(test)]
#[path = "port_check_tests.rs"]
pub(crate) mod tests;
