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

//! Process edge. [`pdf`] is the Chromium engine behind `PdfRenderer`; [`edge`] is the runtime for the async clients.
//! `load` reads framework data files. `test` runs component JavaScript specs. `lint` checks service definitions.
//! `types` writes TypeScript declarations. No arguments start the plain HTTP listener. `serve` starts
//! that listener in the background, with no console log. Database drivers live in [`db`].
//! The search store and backend are placed by [`search`].

// The server, its cluster listeners and its startup load need the `axum` feature and a database driver (`postgres`,
// which `embedded-postgres` includes, or `mysql`). A build without them is a library for the CLI and tests, where those
// items are unused; the default build still lints them.
#![cfg_attr(
    not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))),
    allow(dead_code, unused_imports)
)]

// The agent runtime. Naming it keeps its moqui_core::llm_hooks entry in the binary.
#[cfg(feature = "llm")]
use moqui_llm as _;
// Agent Code's services, the same way.
#[cfg(feature = "code")]
use moqui_code as _;
// git:// locations and the git services. Naming it keeps its moqui_core::extension entry in the binary.
#[cfg(feature = "git")]
use moqui_git as _;
// The email services, the same way.
#[cfg(feature = "smtp")]
use moqui_mail as _;
// The reports, in every build, the same way.
use moqui_report as _;
// The Tools app's database services, in every build, the same way.
use moqui_tools as _;
// The DAV, VCard and ICalendar services and the co-edited document services, in every build, the same way: a build
// without axum names neither crate elsewhere, so their entries would otherwise leave the binary.
use moqui_collab as _;
use moqui_dav as _;
// Vaults and managed instances, under their features, the same way.
#[cfg(feature = "instances")]
use moqui_instance as _;
#[cfg(feature = "vault")]
use moqui_vault_server as _;
// CalcGrid, the same way, where xlsx (the spreadsheet engine) is built in.
#[cfg(feature = "xlsx")]
use moqui_calc as _;
// Optional Overture data for Maps, the same way, under its feature.
#[cfg(feature = "overture")]
use moqui_maps as _;
// The business messaging channels (the sms chat bridge adapter), the same way.
#[cfg(feature = "channels")]
use moqui_channels as _;
// The built-in runtime files and the revision, for the tests alone: a binary names the crate itself (crates/moqui), so
// that an edit to a runtime file or a commit does not compile this one again.
#[cfg(test)]
use moqui_embedded_data as _;

// Certificates by ACME from System › Certificates (plans/archive/Edge-Node2.md §4.8), with the HTTPS listener.
#[cfg(feature = "axum")]
mod acme;
#[cfg(feature = "presenter")]
pub mod browser_worker;
pub mod chromium;
#[cfg(feature = "presenter")]
pub mod presenter;
// The database drivers (crates/moqui-drivers), at their old path.
pub use moqui_drivers as db;
#[cfg(feature = "git")]
mod ci_run;
mod conf_cmd;
// `moqui models`: the built-in engine's catalog, store and hardware report (plans/archive/Machine-Learning.md §2.3)
mod detach;
mod devtools_cmd;
mod dump_seal;
#[cfg(feature = "tui")]
#[doc(hidden)]
pub mod devtools_remote;
#[cfg(any(unix, all(windows, feature = "vault")))]
mod echo;
pub mod edge;
#[cfg(feature = "edge")]
pub mod edge_link;
#[cfg(all(feature = "axum", not(feature = "edge")))]
#[path = "edge_link_off.rs"]
mod edge_link;
mod models_cmd;
#[cfg(feature = "vault")]
mod vault_cmd;
#[cfg(not(feature = "vault"))]
#[path = "vault_cmd_off.rs"]
mod vault_cmd;
// What the edge link and the manager link share: the role answer, the backoff, the link key's certificate (which the
// LAN path presents too).
#[cfg(any(feature = "edge", feature = "manage", feature = "lan"))]
mod link;
// The apps' LAN path (plans/archive/Chat-Mesh.md §4.8): the link key's certificate for moqui-lan/1, the pin and local
// addresses of the client config, and the DNS-SD responder.
#[cfg(feature = "lan")]
mod lan;
// The manager link (plans/archive/Vault-Instances.md §4.4): a managed instance's dialer, and a manager's moqui-manage/1.
mod embedded_checksum;
mod embedded_files;
mod embedded_programs;
mod import_sets;
#[cfg(feature = "embedded-postgres")]
mod import_snapshot;
mod install;
#[cfg(feature = "manage")]
pub mod manage_link;
#[cfg(all(feature = "axum", not(feature = "manage")))]
#[path = "manage_link_off.rs"]
mod manage_link;
// The sealed start's host side: the gate of a server boot, the operator socket and `moqui operator`
// (plans/archive/Sealed-Secrets.md §3.3).
#[cfg(unix)]
pub mod operator;
// The seal of a node the program that started it opens: the desktop app's (plans/archive/Sealed-Secrets.md §3.3).
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
pub mod parent_seal;
// gRPC clients on HTTP/2 connections of our own: the cluster's, the PASS authority's and the edge link's.
#[cfg(feature = "grpc")]
mod grpc_client;
// The host's gRPC listener: the OTLP receiver's and the PASS authority's routes.
#[cfg(feature = "grpc")]
mod grpc_listen;
#[cfg(feature = "print")]
pub mod ipp;
// Load runs from Tools (plans/archive/LoadRunner.md §7): org.moqui.dev.LoadServices.
#[cfg(feature = "test-client")]
mod load_runner;
#[cfg(not(feature = "test-client"))]
#[path = "load_runner_off.rs"]
mod load_runner;
pub mod logging;
#[cfg(all(feature = "devtools", feature = "tui"))]
#[doc(hidden)]
pub mod lsp;
// Media jobs (plans/archive/Media.md §2.3): the media helpers and org.moqui.media.MediaServices; without the media feature the
// services answer not available.
#[cfg(feature = "media")]
pub mod media;
#[cfg(not(feature = "media"))]
#[path = "media_off.rs"]
pub mod media;
// The media of chat files (plans/archive/Media.md §2.5 "Chat"): ChatServices make#AttachmentMedia, in every build; what it does
// in process needs the rtc feature's moqui-audio, the rest the media helper.
mod chat_media;
mod monitor;
// A file's audio for a transcript (plans/archive/Machine-Learning.md §2.9): WAV and Ogg Opus in process, the rest
// through the media helper; in every build.
#[cfg(feature = "pdf")]
pub mod pdf;
mod speech_audio;
// The PASS authority over gRPC (plans/archive/Edge-Node.md §5.5): direct on the gRPC listener and on the edge link, and the
// sender of scripts' calls to one; with gRPC but no edge feature, an off stub for the listener.
#[cfg(feature = "edge")]
mod pass_authority;
#[cfg(all(feature = "grpc", not(feature = "edge")))]
#[path = "pass_authority_off.rs"]
mod pass_authority;
// What the stops of the SMTP listener, the edge node's conf tunnel ports and the XMPP server wait for.
#[cfg(any(feature = "inbound-smtp", feature = "edge", feature = "xmpp"))]
mod held;
// The PROXY header of the SMTP listener and of the edge link's passthrough tunnels.
#[cfg(any(feature = "inbound-smtp", feature = "edge"))]
mod proxy_header;
pub mod qvt_report;
pub mod search;
#[cfg(feature = "inbound-smtp")]
pub mod smtp;
#[cfg(feature = "ssh")]
pub mod ssh;
#[cfg(feature = "sso")]
pub mod sso;
#[cfg(feature = "tui")]
mod term;
#[cfg(feature = "test-client")]
pub mod test_client;
pub mod test_cmd;
#[cfg(feature = "tui")]
pub mod tui;
#[cfg(feature = "tui")]
mod tui_cmd;
#[cfg(feature = "tui")]
pub mod tui_remote;
// `moqui term`: read and drive terminal sessions on a running server (plans/archive/Terminal-Fancy2.md §4.3)
#[cfg(all(feature = "devtools", feature = "tui"))]
mod term_cli;
// `moqui watch`: wait until a page, a sheet, a screen or a record of a running server changes
pub mod types;
pub mod usage;
#[cfg(all(feature = "devtools", feature = "tui"))]
mod watch_cli;
// The request-worker handoff of the SSH server, the SMTP listener, the XMPP server, the edge link, the SIP engine,
// the notification socket and the terminal.
#[cfg(any(feature = "axum", feature = "ssh", feature = "xmpp", feature = "edge"))]
mod scan;
#[cfg(any(
    feature = "axum",
    feature = "ssh",
    feature = "inbound-smtp",
    feature = "xmpp",
    feature = "edge",
    feature = "sip",
    feature = "tui"
))]
mod worker;

mod cluster_edge;
mod cluster_notify;
// whether the kernel's clock is synchronized (plans/archive/Chat-Mesh.md §4.2), read where a server boots
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
mod clock_sync;
#[cfg(any(feature = "axum", feature = "tui"))]
mod recheck;
#[cfg(any(feature = "axum", feature = "tui"))]
pub use recheck::set_recheck_for_tests;
// The `moqui>` command line: SSH's admin shell, and the browser terminal's on a dev instance (devtools).
#[cfg(any(feature = "ssh", all(feature = "devtools", feature = "tui")))]
mod command;
mod tls_pin;

#[cfg(feature = "axum")]
mod channel_body;
#[cfg(feature = "axum")]
mod channels;
#[cfg(feature = "axum")]
mod dav_http;
#[cfg(all(feature = "git", any(feature = "axum", feature = "ssh")))]
mod git_bridge;
#[cfg(all(feature = "axum", feature = "git"))]
mod git_http;
#[cfg(feature = "axum")]
mod guard;
#[cfg(feature = "axum")]
mod guard_share;
#[cfg(feature = "axum")]
mod http;
#[cfg(feature = "axum")]
pub mod in_process;
#[cfg(feature = "axum")]
mod shed;
// the listener registry (plans/archive/Runtime-Config.md §3.1), where a server boots: the boot starts and stops its listeners
// through it
#[cfg(all(feature = "axum", feature = "code"))]
mod agentws;
#[cfg(all(feature = "code", feature = "llm"))]
mod agentws_native;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
mod listeners;
#[cfg(all(feature = "axum", feature = "llm"))]
mod llm;
#[cfg(feature = "axum")]
mod notws;
#[cfg(feature = "axum")]
mod oldest_client;
// the listener list and its busy ports; the check itself runs only where a server boots
mod port_check;
#[cfg(feature = "rtc")]
mod rtc;
#[cfg(not(feature = "rtc"))]
#[path = "rtc_off.rs"]
mod rtc;
#[cfg(feature = "sip")]
mod sip;
#[cfg(not(feature = "sip"))]
#[path = "sip_off.rs"]
mod sip;
#[cfg(feature = "axum")]
mod source_body;
#[cfg(any(feature = "axum", all(feature = "git", feature = "ssh")))]
mod stall;
// the one block a server logs when it is ready
#[cfg(feature = "axum")]
mod startup_report;
#[cfg(feature = "axum")]
mod systemd_notify;
#[cfg(all(feature = "axum", feature = "tui"))]
mod termws;
#[cfg(any(feature = "axum", feature = "inbound-smtp"))]
mod tls;
#[cfg(feature = "xmpp")]
mod xmpp;
#[cfg(not(feature = "xmpp"))]
#[path = "xmpp_off.rs"]
mod xmpp;

/// No arguments start the HTTP listener and block until it stops.
///
/// # Errors
///
/// Returns an error when this build has no HTTP server, the port does not parse, or startup fails.
use moqui_lib::sync::lock;

pub fn serve() -> Result<(), moqui_lib::error::Error> {
    run_server(false)
}

/// [`serve`] for the detached child of `moqui serve`: no stderr log, and the listening line carries the process id.
pub(crate) fn serve_detached() -> Result<(), moqui_lib::error::Error> {
    run_server(true)
}

fn run_server(detached: bool) -> Result<(), moqui_lib::error::Error> {
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    {
        let (runtime, framework) = runtime_framework_dirs();
        let cluster = runtime.join("db/embedded");
        if detached {
            logging::install_without_console();
            // its terminal is not its own: the operator socket alone opens its seal
            #[cfg(unix)]
            operator::terminal::uninstall();
        } else {
            logging::install();
        }
        // no core dump, and on Linux not readable by another process of the user (plans/archive/Sealed-Secrets.md §3.5)
        moqui_core::seal::memory::harden_process();
        // the binary's server starts sealed (plans/archive/Sealed-Secrets.md §3.3): its boot opens the operator socket first;
        // with no Unix socket, a production server starts only with its seal
        #[cfg(unix)]
        operator::require_gate();
        #[cfg(not(unix))]
        NO_SOCKET_GATE.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut silenced = false;
        loop {
            let started = start_server_in(
                runtime.clone(),
                framework.clone(),
                cluster.clone(),
                ListenBind::Property,
            );
            let server = match started {
                Ok(server) => server,
                // sealed while it booted: the listener did not open, and the gate waits again
                Err(err) if systemd_notify::take_sealed_stop() => {
                    tracing::warn!("Sealed while starting ({err}): no listener is open until `moqui operator unseal`");
                    continue;
                }
                Err(err) => return Err(err),
            };
            if detached && !silenced {
                println!("Listening on {} (pid {})", server.listening(), std::process::id());
                let _ = std::io::Write::flush(&mut std::io::stdout());
                detach::silence_stdio();
                silenced = true;
            } else {
                println!("Listening on {}", server.listening());
            }
            // the server's state, which each request, job and background task that ran holds: after a seal it must
            // be let go of, with the decrypted values that work read (§3.5)
            let held = std::sync::Arc::downgrade(server.factory());
            server.wait();
            // a signal while a restart's or a seal's shutdown ran asked the process to stop: it does, rather than boot
            // again as if nothing had been asked
            if stop_asked() {
                tracing::warn!("Stopping: a signal came while the server shut down");
                return Ok(());
            }
            if moqui_core::devtools::restart::restart_requested() {
                return run_again();
            }
            // `moqui operator seal` stopped the server, even if an unseal followed at once: the process stays, and boots
            // again through the gate (§3.5)
            if systemd_notify::take_sealed_stop() {
                #[cfg(unix)]
                let limit = operator::drain_limit();
                #[cfg(not(unix))]
                let limit = moqui_core::seal::memory::DRAIN_DEFAULT;
                match moqui_core::seal::memory::drain(&held, limit, std::time::Duration::from_millis(100)) {
                    moqui_core::seal::memory::AfterSeal::StaySealed => {}
                    moqui_core::seal::memory::AfterSeal::Exit(left) => {
                        tracing::error!(
                            "Alert: sealed, but {left} holders of the server's state still ran {}s after its listeners \
                             and jobs stopped (seal@drain-seconds): the process ends, with the decrypted values that \
                             work holds, and starts again sealed under its unit's Restart=on-failure",
                            limit.as_secs()
                        );
                        std::process::exit(moqui_core::seal::memory::EXIT_SEALED_BUSY);
                    }
                }
                tracing::warn!("Sealed: no listener is open until `moqui operator unseal`");
                continue;
            }
            return Ok(());
        }
    }
    #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
    {
        let _ = detached;
        Err(moqui_lib::error::Error::new("http server is not in this build"))
    }
}

/// Whether a signal asked this process to stop while its server shut down ([`operator`]'s signal handler): then it
/// neither runs again nor waits sealed. Never on a host with no Unix signals.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn stop_asked() -> bool {
    #[cfg(unix)]
    {
        operator::stop_asked()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Run this binary again with the arguments it was given, after a restart asked for from the app has shut the server
/// down (plans/archive/design-dev-aide.md 6.5). On Unix the process is replaced, so its id and `./moq run` stay; elsewhere the
/// new process is started and this one ends.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn run_again() -> Result<(), moqui_lib::error::Error> {
    let exe = std::env::current_exe()
        .map_err(|err| moqui_lib::error::Error::new("could not find this binary to restart it").with_source(err))?;
    let mut command = std::process::Command::new(exe);
    command.args(std::env::args_os().skip(1));
    tracing::warn!("Restarting: running {:?} again", command);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = command.exec();
        Err(moqui_lib::error::Error::new("could not restart").with_source(err))
    }
    #[cfg(not(unix))]
    {
        command
            .spawn()
            .map_err(|err| moqui_lib::error::Error::new("could not restart").with_source(err))?;
        Ok(())
    }
}

/// What the `Listening on` line names, the address clients use: the HTTP listener's (`http`) while it is bound, as before
/// (`moqui serve`, the desktop app's node and the restart test read it as a socket address); else, with HTTP off (port 0),
/// the HTTPS listener's as a URL (`https://0.0.0.0:8443`); else that no web listener is bound (plans/archive/Runtime-Config.md
/// §3.3).
fn listening_text(http: std::net::SocketAddr, https: Option<std::net::SocketAddr>) -> String {
    match https {
        _ if http.port() != 0 => http.to_string(),
        Some(https) => format!("https://{https}"),
        None => "no web address: HTTP is off and HTTPS is not bound".to_string(),
    }
}

/// A running server: its web listeners, its cluster port while it is open, and the others its conf turns on.
/// Drop stops them, then joins the thread that owns the database.
#[must_use = "dropping the server stops the listener"]
pub struct Server {
    address: std::net::SocketAddr,
    https_address: Option<std::net::SocketAddr>,
    factory: Option<std::sync::Arc<moqui_core::context::ExecutionContextFactory>>,
    posts: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    in_process: Option<in_process::InProcess>,
    /// Drops the listener shutdown sender. Empty after the first stop.
    stop: Option<Box<dyn FnOnce() + Send>>,
    thread: Option<std::thread::JoinHandle<Result<(), moqui_lib::error::Error>>>,
}

impl Server {
    /// The address the plain HTTP listener is bound to: where it is now, as it binds again while the server runs
    /// ([`Server::listener_address`]). While HTTP is off (turned off, or a server whose conf leaves it off or whose
    /// HTTP port did not bind at the start), where it bound at the start, or port 0 of 127.0.0.1 when it never bound.
    /// A port of 0 in the request is replaced with the real port.
    #[must_use]
    pub fn address(&self) -> std::net::SocketAddr {
        self.listener_address("HTTP").unwrap_or(self.address)
    }

    /// What the `Listening on` line names ([`listening_text`]): the HTTP listener's address while it is bound, else the
    /// HTTPS listener's as a URL, else that no web listener is bound.
    #[must_use]
    pub fn listening(&self) -> String {
        listening_text(self.address(), self.https_address())
    }

    /// The address the listener whose startup report row is `name` (`HTTP`, `HTTPS`, `gRPC`, `SSH`) is bound to now,
    /// as the listener registry last published it; none while it does not run, or once the server stops.
    #[must_use]
    pub fn listener_address(&self, name: &str) -> Option<std::net::SocketAddr> {
        #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
        {
            self.factory
                .as_ref()?
                .extension_if_present::<listeners::Addresses>()?
                .get(name)
        }
        #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
        {
            let _ = name;
            None
        }
    }

    /// The TCP ports of every listener of the startup report that is bound now, as the listener registry last published
    /// them; none once the server stops. Not those of a program the server started, such as its database.
    #[must_use]
    pub fn tcp_ports(&self) -> Vec<u16> {
        #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
        {
            self.factory
                .as_ref()
                .and_then(|factory| factory.extension_if_present::<listeners::Addresses>())
                .map(|addresses| addresses.tcp_ports())
                .unwrap_or_default()
        }
        #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
        Vec::new()
    }

    /// The SSH server's address while it runs (`ssh-server@enabled` true and bound; it binds again and stops while the
    /// server runs), when this build has the `ssh` feature.
    #[must_use]
    pub fn ssh_address(&self) -> Option<std::net::SocketAddr> {
        #[cfg(feature = "ssh")]
        {
            let factory = self.factory.as_ref()?;
            *lock(&factory.extension(|_| ssh::intake::SshAddress::default()).0)
        }
        #[cfg(not(feature = "ssh"))]
        None
    }

    /// The inbound SMTP listener's address while it runs, in a build with the `inbound-smtp` feature: it is turned on,
    /// moved and off while the server runs (plans/archive/Runtime-Config.md RC8).
    #[must_use]
    pub fn smtp_address(&self) -> Option<std::net::SocketAddr> {
        #[cfg(feature = "inbound-smtp")]
        {
            let factory = self.factory.as_ref()?;
            factory.extension(|_| smtp::SmtpAddress::default()).get()
        }
        #[cfg(not(feature = "inbound-smtp"))]
        {
            None
        }
    }

    /// The call media socket's address while call media runs, in a build with the `rtc` feature: it is turned on, moved
    /// and off while the server runs (plans/archive/Runtime-Config.md RC8).
    #[must_use]
    pub fn rtc_address(&self) -> Option<std::net::SocketAddr> {
        rtc::address(self.factory.as_ref()?)
    }

    /// The embedded TURN server's UDP listener address (else its first stream listener's) while it runs, in a build
    /// with the `rtc` feature: it is turned on, moved and off while the server runs (plans/archive/Runtime-Config.md RC8).
    #[must_use]
    pub fn turn_address(&self) -> Option<std::net::SocketAddr> {
        rtc::turn_address(self.factory.as_ref()?)
    }

    /// The SIP engine's listener address (UDP and TCP, else TLS) while it runs, in a build with the `sip` feature: it is
    /// turned on, moved and off while the server runs (plans/archive/Runtime-Config.md RC8).
    #[must_use]
    pub fn sip_address(&self) -> Option<std::net::SocketAddr> {
        sip::address(self.factory.as_ref()?)
    }

    /// The XMPP server's s2s port's address now (federation, `xmpp-server@s2s-enabled`), when this build has the `xmpp`
    /// feature and its node runs with it.
    #[must_use]
    pub fn xmpp_s2s_address(&self) -> Option<std::net::SocketAddr> {
        #[cfg(feature = "xmpp")]
        {
            self.factory.as_ref().and_then(|factory| xmpp::s2s_address(factory))
        }
        #[cfg(not(feature = "xmpp"))]
        {
            None
        }
    }

    /// The XMPP listeners' addresses (STARTTLS, direct TLS) now, when this build has the `xmpp` feature and its XMPP
    /// server runs (`xmpp-server@enabled` true, for its domain) with `xmpp-server@port` or `xmpp-server@tls-port`: they
    /// follow the server turned on, moved and off while it runs (plans/archive/Runtime-Config.md RC8).
    #[must_use]
    pub fn xmpp_addresses(&self) -> (Option<std::net::SocketAddr>, Option<std::net::SocketAddr>) {
        #[cfg(feature = "xmpp")]
        {
            match self.factory.as_ref() {
                Some(factory) => xmpp::addresses(factory),
                None => (None, None),
            }
        }
        #[cfg(not(feature = "xmpp"))]
        {
            (None, None)
        }
    }

    /// The host's gRPC listener's address (`grpc_listen`), when this build has the `grpc` feature and a service on it
    /// is on: the OTLP/gRPC receiver (`<telemetry><receiver grpc-enabled="true">`) or the PASS authority
    /// (`moqui_conf__pass_authority__grpc_enabled=true`).
    #[must_use]
    pub fn grpc_address(&self) -> Option<std::net::SocketAddr> {
        self.listener_address("gRPC")
    }

    /// The public HTTPS listener, when one is running (`webapp-list/webapp[webroot]@https-listen-port`, certificates in
    /// `runtime/cert`): where it is now ([`Server::listener_address`]), else where it bound at the start.
    #[must_use]
    pub fn https_address(&self) -> Option<std::net::SocketAddr> {
        self.listener_address("HTTPS").or(self.https_address)
    }

    /// The node's web app in this process, with or without ports: requests and sockets of a program that hosts the
    /// node ([`start_embedded_with`]), with no TCP between.
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    #[must_use]
    pub fn in_process(&self) -> Option<&in_process::InProcess> {
        self.in_process.as_ref()
    }

    /// The cluster port's address while it is open ([`Server::listener_address`]): with `cluster-member@listen="auto"`
    /// (the default) only while another member is live, `on` always, `off` never (plans/archive/Runtime-Config.md §3.5). Empty
    /// `cluster-member@https-port` binds 8444; `0` is ephemeral, and this is the address the kernel chose.
    #[must_use]
    pub fn cluster_address(&self) -> Option<std::net::SocketAddr> {
        self.listener_address("Cluster")
    }

    /// The factory serving this process. Gone once drop has started.
    #[must_use]
    pub fn factory(&self) -> &std::sync::Arc<moqui_core::context::ExecutionContextFactory> {
        self.factory.as_ref().expect("server factory is gone")
    }

    /// Topics accepted from cluster peers (`POST /cluster/{topic}` or the SSH channel), in arrival order.
    #[must_use]
    pub fn cluster_posts(&self) -> Vec<String> {
        lock(&self.posts).clone()
    }

    /// Whether the listener has exited, after Ctrl-C or SIGTERM (handled on the server thread) or a failure.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.thread.as_ref().is_none_or(std::thread::JoinHandle::is_finished)
    }

    /// Block until the listener exits. Ctrl-c is handled on the server thread. This does not drop
    /// the shutdown sender first, so a test that only wants ctrl-c shutdown can call this.
    pub fn wait(mut self) {
        self.factory.take();
        if let Some(thread) = self.thread.take() {
            join_server(thread);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The serve thread still holds the factory until its cluster listener has stopped.
        self.factory.take();
        if let Some(stop) = self.stop.take() {
            stop();
        }
        if let Some(thread) = self.thread.take() {
            join_server(thread);
        }
    }
}

/// [`start_server`] with the web listeners from the conf and the properties set before it (each one's switch and port,
/// `webapp-list/webapp[webroot]@http-bind`), as `moqui run` reads them, rather than on an address: a web port that does
/// not bind is a Failed row on System Home, and the server starts without it (plans/archive/Runtime-Config.md §6).
///
/// # Errors
///
/// Returns an error when this build has no HTTP server or the boot fails.
pub fn start_server_by_conf(
    runtime_dir: impl AsRef<std::path::Path>,
    framework_dir: impl AsRef<std::path::Path>,
    cluster_dir: impl AsRef<std::path::Path>,
) -> Result<Server, moqui_lib::error::Error> {
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    {
        start_server_in(
            runtime_dir.as_ref().to_path_buf(),
            framework_dir.as_ref().to_path_buf(),
            cluster_dir.as_ref().to_path_buf(),
            ListenBind::Property,
        )
    }
    #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
    {
        let _ = (runtime_dir, framework_dir, cluster_dir);
        Err(moqui_lib::error::Error::new("http server is not in this build"))
    }
}

/// Start the listener on `bind` against an embedded cluster at `cluster_dir`.
///
/// An empty `moqui.basic.Enumeration` table loads framework seed data. The connection pool is
/// large enough for the request and service caps. Drop the returned server to stop the listener
/// and the postmaster.
///
/// # Errors
///
/// Returns an error when this build has no HTTP server, boot fails, or the port cannot be bound.
pub fn start_server(
    runtime_dir: impl AsRef<std::path::Path>,
    framework_dir: impl AsRef<std::path::Path>,
    cluster_dir: impl AsRef<std::path::Path>,
    bind: std::net::SocketAddr,
) -> Result<Server, moqui_lib::error::Error> {
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    {
        start_server_in(
            runtime_dir.as_ref().to_path_buf(),
            framework_dir.as_ref().to_path_buf(),
            cluster_dir.as_ref().to_path_buf(),
            ListenBind::Address(bind),
        )
    }
    #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
    {
        let _ = (runtime_dir, framework_dir, cluster_dir, bind);
        Err(moqui_lib::error::Error::new("http server is not in this build"))
    }
}

/// Start the server in the calling program on the runtime at `runtime_dir`, as `moqui` run does: the listeners from
/// the conf and the properties the caller sets with [`moqui_lib::env::set_property`] first (each listener's switch and
/// port, `webapp-list/webapp[webroot]@http-listen-enabled` and `@http-listen-port`, `@http-bind`,
/// `cluster-member@https-port` and the rest; plans/archive/Runtime-Config.md §3.2), the embedded cluster in `db/embedded`, and
/// the framework from `MOQUI_FRAMEWORK` or beside the runtime. For a program that hosts the node itself, such as the desktop app
/// (plans/archive/Mobile-Desktop.md, configuration 2). Drop the returned server to stop it and the postmaster.
///
/// # Errors
///
/// Returns an error when this build has no HTTP server, boot fails, or a port cannot be bound.
pub fn start_embedded(runtime_dir: &std::path::Path) -> Result<Server, moqui_lib::error::Error> {
    start_embedded_with(runtime_dir, true)
}

/// [`start_embedded`], with `ports` false for a node with no HTTP or cluster port at all: the host reaches it in
/// process only ([`Server::in_process`]), as the desktop app's window does (plans/archive/Mobile-Desktop.md, configuration 2).
/// The other listeners (SSH, SMTP, calls) open only as their properties ask, as on any node.
///
/// # Errors
///
/// Returns an error when this build has no HTTP server, boot fails, or a port cannot be bound.
pub fn start_embedded_with(runtime_dir: &std::path::Path, ports: bool) -> Result<Server, moqui_lib::error::Error> {
    #[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
    {
        process_started();
        let framework = framework_from_env(runtime_dir);
        let cluster = runtime_dir.join("db/embedded");
        let bind = if ports { ListenBind::Property } else { ListenBind::None };
        start_server_in(runtime_dir.to_path_buf(), framework, cluster, bind)
    }
    #[cfg(not(all(feature = "axum", any(feature = "postgres", feature = "mysql"))))]
    {
        let _ = (runtime_dir, ports);
        Err(moqui_lib::error::Error::new("http server is not in this build"))
    }
}

/// A runtime booted with no listeners, for `moqui tui` (plans/archive/Screen-TUI-Impl.md 4.1). Drop it to flush what is only in
/// memory (telemetry, sessions), flush telemetry and close the database, as a server does when it stops.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[must_use = "dropping the runtime shuts it down"]
pub struct LocalRuntime {
    process: Option<ServeProcess>,
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
impl LocalRuntime {
    /// The booted factory.
    ///
    /// # Panics
    ///
    /// Never: the process holds its factory until the runtime is dropped.
    #[must_use]
    pub fn factory(&self) -> &std::sync::Arc<moqui_core::context::ExecutionContextFactory> {
        self.process
            .as_ref()
            .and_then(|process| process.factory.as_ref())
            .expect("a local runtime holds its factory")
    }
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
impl Drop for LocalRuntime {
    fn drop(&mut self) {
        if let Some(factory) = self.process.as_ref().and_then(|process| process.factory.as_ref()) {
            // Sessions are flushed before the process closes its facades.
            if let Err(err) = factory.flush_sessions() {
                tracing::warn!("Session flush failed: {err}");
            }
        }

        self.process.take();
    }
}

/// Boot the runtime at `runtime_dir` against the embedded cluster at `cluster_dir` with no listeners: no HTTP, SSH,
/// cluster or SMTP port, and no cluster membership. An empty database loads its seed data as a server's first start does.
///
/// # Errors
///
/// Returns an error when the boot fails.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
pub fn start_local(
    runtime_dir: impl AsRef<std::path::Path>,
    framework_dir: impl AsRef<std::path::Path>,
    cluster_dir: impl AsRef<std::path::Path>,
) -> Result<LocalRuntime, moqui_lib::error::Error> {
    let process = boot_server_factory(
        runtime_dir.as_ref(),
        framework_dir.as_ref(),
        cluster_dir.as_ref(),
        true,
        Listeners::None,
    )?;
    if process.factory.is_none() {
        return Err(moqui_lib::error::Error::new("the local runtime has no factory"));
    }
    Ok(LocalRuntime { process: Some(process) })
}

fn join_server(thread: std::thread::JoinHandle<Result<(), moqui_lib::error::Error>>) {
    match thread.join() {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::error!("http server: {err}"),
        Err(_) => tracing::error!("http server thread panicked"),
    }
}

/// `pg_dump --format=custom` of the embedded `moqui` database at `dir`, with the Postgres install of the runtime
/// directory (`MOQUI_RUNTIME`).
///
/// # Errors
///
/// Returns an error when the cluster does not start or `pg_dump` fails. A postmaster this call started is
/// stopped before it returns. A postmaster that was already live keeps running.
pub fn save_db(
    dir: impl AsRef<std::path::Path>,
    dump: impl AsRef<std::path::Path>,
) -> Result<(), moqui_lib::error::Error> {
    db::embedded::save_db(&runtime_framework_dirs().0, dir.as_ref(), dump.as_ref())
}

/// `pg_restore --format=custom` into the embedded `moqui` database at `dir`, with the Postgres install of the runtime
/// directory (`MOQUI_RUNTIME`).
///
/// # Errors
///
/// Returns an error when the cluster does not start or `pg_restore` fails. A postmaster this call started is
/// stopped before it returns. A postmaster that was already live keeps running.
pub fn load_save(
    dir: impl AsRef<std::path::Path>,
    dump: impl AsRef<std::path::Path>,
) -> Result<(), moqui_lib::error::Error> {
    db::embedded::load_save(&runtime_framework_dirs().0, dir.as_ref(), dump.as_ref())
}

/// The runtime directory of `save-db` or `load-save`, with its seal opened where it can be ([`dump_seal::open`]).
fn runtime_with_open_seal() -> std::path::PathBuf {
    let (runtime, framework) = runtime_framework_dirs();
    if moqui_core::seal::file::path_in(&runtime).exists() {
        // before the seal is read or an operator is asked (plans/archive/Sealed-Secrets.md §3.5)
        moqui_core::seal::memory::harden_process();
    }
    dump_seal::open(&runtime, &framework, moqui_core::seal::terminal::gate());
    runtime
}

/// The option of `save-db` (`--recipient <age1...>`) or `load-save` (`--identity <file>`, `-` for stdin) after its two
/// paths: the recipient's text, or the identity file's (plans/archive/Security-Review.md SEC-CLI-114).
fn backup_key_option(command: &str, rest: &[String]) -> Result<Option<String>, moqui_lib::error::Error> {
    let wanted = if command == "save-db" {
        "--recipient"
    } else {
        "--identity"
    };
    let value = match rest {
        [] => return Ok(None),
        [flag, value] if flag == wanted => value.clone(),
        [flag] if flag.starts_with(&format!("{wanted}=")) => flag[wanted.len() + 1..].to_string(),
        _ => {
            return Err(moqui_lib::error::Error::new(format!(
                "{command} takes <cluster-dir> <dump-file> [{wanted} {}]",
                if command == "save-db" { "<age1...>" } else { "<file>|-" }
            )))
        }
    };
    if command == "save-db" {
        return Ok(Some(value));
    }
    let text = if value == "-" {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
            .map_err(|err| moqui_lib::error::Error::new("could not read the backup key from stdin").with_source(err))?;
        text
    } else {
        std::fs::read_to_string(&value).map_err(|err| {
            moqui_lib::error::Error::new(format!("could not read the backup key {value}")).with_source(err)
        })?
    };
    Ok(Some(text))
}

/// The process entry of a moqui binary: [`dispatch`] on the command line arguments, the line it returns printed, and
/// exit status 1 with the error on stderr when it fails. The detached child of `moqui serve` writes that error on
/// stdout, which is the pipe its parent is reading. A binary that links component crates names each one
/// (`use my_component as _;`) so its `submit_component!` entry is kept, and moqui-embedded-data the same way for its
/// built-in runtime files.
pub fn main() {
    process_started();
    declare_main_stack();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(status) = terminal_helper(&args) {
        std::process::exit(status);
    }
    // a command that opens a seal, with an operator or none, is no more open to its user's other processes than a
    // server (plans/archive/Sealed-Secrets.md §3.5)
    moqui_core::seal::memory::harden_at_open();
    // at a terminal, a boot asks there for what the seal needs instead of stopping (plans/archive/Sealed-Secrets.md §3.3)
    #[cfg(unix)]
    operator::terminal::install();
    match dispatch(args) {
        Ok(Some(line)) => println!("{line}"),
        Ok(None) => {}
        Err(err) => {
            if detach::already_detached() {
                println!("{}", err.to_string().replace('\n', " "));
            } else {
                eprintln!("{err}");
            }
            std::process::exit(1);
        }
    }
}

/// The browser terminal's helper modes (plans/archive/Terminal-Fancy.md §7.2): when the first argument names one, run
/// it and answer its exit status, else `None`. `term-exec` becomes the program of a host session on its pty, and
/// answers only when it could not; `term-hold` is the holder of host sessions (`term::hold`), which outlives the
/// server; `browser-worker` runs the presenter's browsers (plans/archive/Assist-Presenter.md §2.2); `calc-try` tries an
/// agent's edit of a sheet, where it can be ended (`moqui_calc::apart`); `parse` reads one file that someone else wrote
/// (`moqui_core::apart`). Every binary that hosts a server calls this before anything else: [`main`], and the Desktop app's, whose node in process starts its
/// own executable. It takes no conf and starts no runtime.
pub fn terminal_helper(args: &[String]) -> Option<i32> {
    #[cfg(feature = "xlsx")]
    {
        moqui_calc::apart::offer();
        moqui_calc::book::offer_apart();
    }
    moqui_core::apart::offer();
    match args.first().map(String::as_str) {
        Some(moqui_core::apart::MODE) => Some(moqui_core::apart::serve()),
        #[cfg(feature = "xlsx")]
        Some(moqui_calc::apart::MODE) => Some(moqui_calc::apart::serve()),
        #[cfg(all(feature = "tui", feature = "devtools", unix))]
        Some("term-exec") => Some(term::exec::term_exec()),
        #[cfg(all(feature = "tui", feature = "devtools", unix))]
        Some("term-hold") => Some(term::hold::term_hold()),
        #[cfg(feature = "presenter")]
        Some("browser-worker") => Some(browser_worker::main(&args[1..])),
        _ => None,
    }
}

/// Declare the main thread's stack to the script engine ([`moqui_core::script::declare_thread_stack`]): `moqui load` and
/// `moqui test` run their data loads and specs on it. Its size is [`main_stack_size`]. Not declared, the engine counts
/// on 1 MiB of it, which a demo data load's chain of services passed in a Debug build. On Windows (whose main thread has
/// 1 MiB) it is left to the engine.
fn declare_main_stack() {
    #[cfg(unix)]
    {
        let limit = rustix::process::getrlimit(rustix::process::Resource::Stack).current;
        let pointer = std::mem::size_of::<usize>();
        let args = std::env::args_os().map(|arg| arg.len() + 1 + pointer).sum::<usize>();
        let env = std::env::vars_os()
            .map(|(key, value)| key.len() + value.len() + 2 + pointer)
            .sum::<usize>();
        if let Some(size) = main_stack_size(limit, args + env) {
            moqui_core::script::declare_thread_stack(size);
        }
    }
}

/// The main thread's stack below `main`, to declare: the stack limit (`ulimit -s`, about 8 MiB by default on macOS and
/// Linux; the main thread's stack is that size, counted from its top), less what sits above `main` on it: the arguments
/// and the environment (`args_env` bytes, which Linux lets reach a quarter of the limit), and 1 MiB for the rest (the
/// auxiliary vector, the runtime's start; a few KiB). A size larger than the real stack would turn the engine's clean
/// `stack overflow` into a crash, so this errs short. `None`, leaving the thread to the engine, with no limit
/// (`unlimited`, which has no floor to declare) or when what is left would give scripts less than a thread not declared
/// (half of 2 MiB).
#[cfg(unix)]
fn main_stack_size(limit: Option<u64>, args_env: usize) -> Option<usize> {
    const ABOVE_MAIN: usize = 1024 * 1024;
    const MIN_DECLARED: usize = 2 * 1024 * 1024;
    let limit = usize::try_from(limit?).unwrap_or(usize::MAX);
    let size = limit.saturating_sub(ABOVE_MAIN).saturating_sub(args_env);
    (size >= MIN_DECLARED).then_some(size)
}

/// When this process started: set first thing in [`main`], or on the first call when the host is embedded.
pub(crate) fn process_started() -> std::time::Instant {
    static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *STARTED.get_or_init(std::time::Instant::now)
}

/// Whether a request's peer is this machine: a loopback address that is the connection's own. The client an edge
/// node names for a request it forwards, or a tunnel it carries, is never this machine, even when it names loopback
/// (a client on the edge node's machine, or an edge node that lies) (SEC-CLU-01). The web listeners' rule, and the
/// terminal's (`term::access`), which a build with SSH or the terminal client and no web server has too.
pub(crate) fn local_peer(peer: std::net::IpAddr, via: moqui_core::web::RequestVia) -> bool {
    via != moqui_core::web::RequestVia::Edge && peer.to_canonical().is_loopback()
}

/// The shell task that trusts the development root. The binary only points at it.
pub(crate) const TRUST_DEV_CERT: &str = if cfg!(windows) {
    "moq.cmd trust-dev-cert"
} else {
    "./moq trust-dev-cert"
};

/// No arguments start the HTTP server. `serve` starts that server in the background and writes no console log.
/// With no command, `--port`, `--conf`, `--no-run-es`, and `-D name=value`
/// set the listen port, the runtime conf, and other properties for that run. `help`, `--help`, `-h`, and `-?`
/// print the command list ([`usage::overview`]). `save-db` and `load-save` take a cluster directory and a dump file.
/// `load` takes `name=value` pairs. `test` runs the JavaScript specs in each component's `test` directory.
/// `test-client` runs the client specs of `test/client` against a running server. `lint` takes an optional service
/// file. `lint --screens` checks the screen and form XML and may write a report file.
/// `lint --groovy` reports the Groovy idioms left in a component tree such as mantle, and `convert --groovy` makes the
/// mechanical rewrites (map literals, `context + [...]`, Elvis, EDI grammar files), printing them, and writes them with `--write`.
/// `types` writes TypeScript declarations for the loaded definitions, by default into `types/` in the runtime directory.
///
/// # Errors
///
/// Returns an error for an unknown command, a command with the wrong arguments, an unknown help topic, an unknown
/// load flag, or when a command fails.
pub fn dispatch<I, S>(args: I) -> Result<Option<&'static str>, moqui_lib::error::Error>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    register_build();
    let mut args: Vec<String> = args.into_iter().map(|arg| arg.as_ref().to_string()).collect();
    // only before the command, so a command's own argument of that name is left to it
    if args.first().is_some_and(|arg| arg == "--installed") {
        args.remove(0);
        let runtime = install::destination()?;
        if !moqui_core::context::layout::is_runtime(&runtime) {
            return Err(moqui_lib::error::Error::new(
                "the shared directory is not a runtime; run moqui install first",
            ));
        }
        for name in ["MOQUI_RUNTIME", "MOQUI_FRAMEWORK"] {
            if std::env::var_os(name).is_some() {
                eprintln!("--installed overrides {name}");
            }
        }
        moqui_lib::env::set_property("MOQUI_INSTALLED_RUNTIME", runtime.to_string_lossy());
    }
    // the desktop app's sidecar node and its backups: stdin is the app's socket, which opens the seal (parent_seal)
    #[cfg(all(unix, feature = "axum", any(feature = "postgres", feature = "mysql")))]
    if args.first().is_some_and(|arg| arg == parent_seal::FLAG) {
        let rest = args.split_off(1);
        parent_seal::from_stdin()?;
        match rest.first().map(String::as_str) {
            Some("save-db" | "load-save") => parent_seal::open_for_tool(&runtime_framework_dirs().0)?,
            _ if usage::is_server_invocation(&rest) => {}
            _ => {
                return Err(moqui_lib::error::Error::new(format!(
                    "{} goes before a server's arguments, save-db or load-save",
                    parent_seal::FLAG
                )))
            }
        }
        return dispatch(rest);
    }
    if let Some(help) = usage::help_request(&args) {
        return help.map(Some);
    }
    if usage::is_server_invocation(&args) {
        let opts = usage::parse_server_args(&args)?;
        opts.apply();
        serve()?;
        return Ok(None);
    }
    match args.as_slice() {
        [command, file] if command == "check-js-module" => {
            let source =
                std::fs::read_to_string(file).map_err(|err| moqui_lib::error::Error::new(format!("{file}: {err}")))?;
            moqui_core::script::standalone::check_library_module(&source, std::time::Duration::from_secs(3))
                .map_err(moqui_lib::error::Error::new)?;
            Ok(None)
        }
        [command, dir, file, rest @ ..] if command == "save-db" => {
            let recipient = backup_key_option(command, rest)?;
            db::embedded::save_db_to(
                &runtime_with_open_seal(),
                dir.as_ref(),
                file.as_ref(),
                recipient.as_deref(),
            )?;
            Ok(None)
        }
        [command, dir, file, rest @ ..] if command == "load-save" => {
            let identity = backup_key_option(command, rest)?;
            db::embedded::load_save_with(
                &runtime_with_open_seal(),
                dir.as_ref(),
                file.as_ref(),
                identity.as_deref(),
            )?;
            Ok(None)
        }
        [command] if command == "version" || command == "--version" => {
            println!("{}", version_text());
            Ok(None)
        }
        [command, rest @ ..] if command == "serve" => {
            let opts = usage::parse_server_args(rest)?;
            if !detach::already_detached() {
                detach::spawn_and_wait()?;
                return Ok(None);
            }
            opts.apply();
            serve_detached()?;
            Ok(None)
        }
        [command, rest @ ..] if command == "tui" => {
            #[cfg(feature = "tui")]
            {
                tui_cmd::run(&tui_cmd::parse(rest)?)?;
                Ok(None)
            }
            #[cfg(not(feature = "tui"))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui tui: this build has no terminal client (the tui feature, which every package has)",
                ))
            }
        }
        [command, rest @ ..] if command == "types" => {
            dispatch_types(rest)?;
            Ok(None)
        }
        [command, ..] if command == "trust-dev-cert" => Err(moqui_lib::error::Error::new(format!(
            "run {TRUST_DEV_CERT} to configure per-user certificate trust"
        ))),
        [command, rest @ ..] if command == "dev-cert" => {
            let (mut shared, mut replace, mut rotate) = (false, false, false);
            for flag in rest {
                match flag.as_str() {
                    "--shared" => shared = true,
                    "--replace" => replace = true,
                    "--rotate" => rotate = true,
                    _ => {
                        return Err(moqui_lib::error::Error::new(
                            "usage: moqui dev-cert [--shared] [--replace] [--rotate]",
                        ))
                    }
                }
            }
            #[cfg(any(feature = "axum", feature = "inbound-smtp"))]
            {
                if shared {
                    install::shared_dir()?;
                }
                let options = tls::DevCertOptions {
                    establish: shared,
                    replace,
                    rotate,
                };
                tls::prepare_dev_cert(&runtime_framework_dirs().0.join("cert"), options)?;
                if rotate {
                    println!(
                        "Made a new development root and issuer. Run {TRUST_DEV_CERT} to trust the new root (it \
                         removes the old one), and restart the dev servers that use it."
                    );
                }
                Ok(None)
            }
            #[cfg(not(any(feature = "axum", feature = "inbound-smtp")))]
            {
                let _ = (shared, replace, rotate);
                Err(moqui_lib::error::Error::new("this build has no TLS listener"))
            }
        }
        [command, rest @ ..] if command == "install" => {
            install::install(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "embedded" => {
            embedded_files::dispatch(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "conf" => {
            conf_cmd::dispatch(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "models" => {
            models_cmd::dispatch(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "operator" => {
            #[cfg(unix)]
            {
                operator::client::dispatch(rest)?;
                Ok(None)
            }
            #[cfg(not(unix))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui operator: the operator socket is a Unix socket, not on this platform",
                ))
            }
        }
        [command, rest @ ..] if command == "vault" => {
            vault_cmd::dispatch(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "check" => {
            devtools_cmd::dispatch_check(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "refs" => {
            devtools_cmd::dispatch_refs(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "autodoc" => {
            devtools_cmd::dispatch_autodoc(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "surface" => {
            devtools_cmd::dispatch_surface(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "term" => {
            #[cfg(all(feature = "devtools", feature = "tui"))]
            {
                let code = term_cli::dispatch(rest)?;
                if code != 0 {
                    std::process::exit(code);
                }
                Ok(None)
            }
            #[cfg(not(all(feature = "devtools", feature = "tui")))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui term is not built into this host: it is in the Maximal (default) and Debug packages (the \
                     devtools feature)",
                ))
            }
        }
        [command, rest @ ..] if command == "watch" => {
            #[cfg(all(feature = "devtools", feature = "tui"))]
            {
                let code = watch_cli::dispatch(rest)?;
                if code != 0 {
                    std::process::exit(code);
                }
                Ok(None)
            }
            #[cfg(not(all(feature = "devtools", feature = "tui")))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui watch is not built into this host: it is in the Maximal (default) and Debug packages (the \
                     devtools feature)",
                ))
            }
        }
        [command, rest @ ..] if command == "lsp" => {
            #[cfg(all(feature = "devtools", feature = "tui"))]
            {
                lsp::dispatch_lsp(rest)?;
                Ok(None)
            }
            #[cfg(not(all(feature = "devtools", feature = "tui")))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui lsp is not built into this host: it is in the Maximal (default) and Debug packages, and in Lite \
                     built with --features devtools (the devtools feature)",
                ))
            }
        }
        [command, rest @ ..] if command == "test" => {
            moqui_lib::env::set_property("MOQUI_SHARED_RUNTIME", "off");
            // its scratch runtimes and the server it serves take the dev seal (plans/archive/Sealed-Secrets.md S4)
            moqui_core::seal::set_test_run();
            test_cmd::dispatch_test(rest)?;
            Ok(None)
        }
        [command, rest @ ..] if command == "ci-run" => {
            #[cfg(feature = "git")]
            {
                // the job's result is the exit code: 0 success, 1 failure, 2 error, 3 the job is gone
                match ci_run::dispatch(rest)? {
                    0 => Ok(None),
                    code => std::process::exit(code),
                }
            }
            #[cfg(not(feature = "git"))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui ci-run is not built into this host (the git feature)",
                ))
            }
        }
        [command, rest @ ..] if command == "test-client" => {
            #[cfg(feature = "test-client")]
            {
                moqui_core::seal::set_test_run();
                test_client::dispatch_test_client(rest)?;
                Ok(None)
            }
            #[cfg(not(feature = "test-client"))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui test-client: this build has no client test runner (the test-client feature, which every package has)",
                ))
            }
        }
        [command, rest @ ..] if command == "test-load" => {
            #[cfg(feature = "test-client")]
            {
                test_client::dispatch_test_load(rest)?;
                Ok(None)
            }
            #[cfg(not(feature = "test-client"))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui test-load: this build has no load runner (the test-client feature, which every package has)",
                ))
            }
        }
        [command, rest @ ..] if command == "journey" => {
            #[cfg(feature = "test-client")]
            {
                moqui_core::seal::set_test_run();
                test_client::dispatch_journey(rest)?;
                Ok(None)
            }
            #[cfg(not(feature = "test-client"))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "moqui journey: this build has no journey runner (the test-client feature, which every package has)",
                ))
            }
        }
        [command, rest @ ..] if command == "import-snapshot" => {
            #[cfg(feature = "embedded-postgres")]
            {
                import_snapshot::dispatch(rest)?;
                Ok(None)
            }
            #[cfg(not(feature = "embedded-postgres"))]
            {
                let _ = rest;
                Err(moqui_lib::error::Error::new(
                    "import-snapshot requires an embedded-postgres build",
                ))
            }
        }
        [command, rest @ ..] if command == "load" => {
            let flags = parse_load_args(rest)?;
            REFUSE_UNSEALED_LOAD.store(true, std::sync::atomic::Ordering::SeqCst);
            dispatch_load(&flags)?;
            Ok(None)
        }
        [command, flag, rest @ ..] if command == "lint" && flag == "--entities" => {
            devtools_cmd::dispatch_entity_lint(rest)?;
            Ok(None)
        }
        [command, flag, rest @ ..] if command == "lint" && flag == "--scripts" => {
            devtools_cmd::dispatch_script_lint(rest)?;
            Ok(None)
        }
        [command, flag, dirs @ ..] if command == "lint" && flag == "--groovy" && !dirs.is_empty() => {
            let show_all = dirs.iter().any(|arg| arg == "--all");
            let roots: Vec<std::path::PathBuf> = dirs.iter().filter(|arg| *arg != "--all").map(Into::into).collect();
            if roots.is_empty() {
                return Err(usage::command_usage("lint"));
            }
            let report = moqui_devkit::screen_lint::lint_groovy(&roots, show_all)
                .map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
            print!("{}", report.render());
            Ok(None)
        }
        [command, flag, rest @ ..] if command == "convert" && flag == "--groovy" => {
            let write = rest.first().is_some_and(|arg| arg == "--write");
            let dirs = if write { &rest[1..] } else { rest };
            if dirs.is_empty() {
                return Err(usage::command_usage("convert"));
            }
            let roots: Vec<std::path::PathBuf> = dirs.iter().map(Into::into).collect();
            let report = moqui_devkit::groovy_convert::convert_tree(&roots, write)
                .map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
            print!("{}", report.render());
            Ok(None)
        }
        [command, flag, mode, rest @ ..]
            if command == "lint" && flag == "--screens" && mode == "--qvt-static" && rest.len() <= 1 =>
        {
            dispatch_lint_qvt_static(rest.first().map(String::as_str))?;
            Ok(None)
        }
        [command, flag, rest @ ..] if command == "lint" && flag == "--screens" && rest.len() <= 1 => {
            dispatch_lint_screens(rest.first().map(String::as_str))?;
            Ok(None)
        }
        [command, flag, rest @ ..] if command == "lint" && flag == "--report-defaults" && rest.len() <= 1 => {
            dispatch_report_defaults(rest.first().map(String::as_str))?;
            Ok(None)
        }
        [command, flag] if command == "lint" && flag == "--groovy" => Err(usage::command_usage("lint")),
        [command] if command == "lint" => {
            dispatch_lint(None)?;
            Ok(None)
        }
        [command, path] if command == "lint" => {
            dispatch_lint(Some(path))?;
            Ok(None)
        }
        _ => Err(usage_error(&args)),
    }
}

/// A known command with the wrong arguments names that command. Anything else is an unknown command.
fn usage_error(args: &[String]) -> moqui_lib::error::Error {
    match args.first().map(String::as_str) {
        Some(
            name @ ("save-db" | "load-save" | "lint" | "convert" | "types" | "load" | "test" | "tui" | "serve"
            | "version" | "embedded" | "operator"),
        ) => usage::command_usage(name),
        Some("--version") => usage::command_usage("version"),
        Some(name) => usage::unknown_command(name),
        None => usage::unknown_command(""),
    }
}

/// `MOQUI_RUNTIME`, default [`default_runtime_dir`], and `MOQUI_FRAMEWORK`, default `framework` beside the runtime.
/// Like Moqui's `moqui.runtime`: an install runs from its own directory unless told otherwise. The files built into the
/// binary are mounted on them ([`embedded_files::mount`]), so every command reads the ones not on disk from the binary.
fn runtime_framework_dirs() -> (std::path::PathBuf, std::path::PathBuf) {
    let runtime = moqui_lib::env::get_property("MOQUI_INSTALLED_RUNTIME")
        .map(std::ffi::OsString::from)
        .or_else(|| std::env::var_os("MOQUI_RUNTIME"))
        .filter(|dir| !dir.is_empty())
        .map_or_else(default_runtime_dir, Into::into);
    let framework = framework_from_env(&runtime);
    embedded_files::mount(&runtime, &framework);
    (runtime, framework)
}

/// The runtime when `MOQUI_RUNTIME` is not set, found from the working directory and never from the executable, so one
/// binary serves several instances, each started in its own directory ([`runtime_dir_in`]).
fn default_runtime_dir() -> std::path::PathBuf {
    let start = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    runtime_dir_in(&start)
}

/// `runtime` in `start` when it is a runtime (`context::layout::is_runtime`); else `start` itself when it is one (an unpacked
/// archive, or `/opt/moqui`, started in its own directory); else `runtime` in `start`, a new one that the server and
/// `moqui load` make the basic structure of, reading the files built into the binary in place.
fn runtime_dir_in(start: &std::path::Path) -> std::path::PathBuf {
    let local = start.join("runtime");
    if !moqui_core::context::layout::is_runtime(&local) && moqui_core::context::layout::is_runtime(start) {
        return start.to_path_buf();
    }
    local
}

/// The first of `local`, `runtime` beside `exe` and the directory of `exe` that is a runtime (`layout::is_runtime`): the
/// desktop app's search before it uses its bundled runtime, since an app is started from anywhere. `moqui` itself
/// looks only in its working directory ([`runtime_dir_in`]).
pub fn find_runtime_dir(local: &std::path::Path, exe: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let exe_dir = exe.and_then(std::path::Path::parent);
    std::iter::once(local.to_path_buf())
        .chain(exe_dir.map(|dir| dir.join("runtime")))
        .chain(exe_dir.map(std::path::Path::to_path_buf))
        .find(|dir| moqui_core::context::layout::is_runtime(dir))
}

/// Create `dir` and its parents when missing.
#[cfg(any(feature = "postgres", feature = "mysql"))]
fn create_dir(dir: &std::path::Path) -> Result<(), moqui_lib::error::Error> {
    std::fs::create_dir_all(dir)
        .map_err(|err| moqui_lib::error::Error::new(format!("could not create {}", dir.display())).with_source(err))
}

/// `dir` as an absolute path with no links.
#[cfg(any(feature = "postgres", feature = "mysql"))]
fn canonical_dir(dir: &std::path::Path) -> Result<std::path::PathBuf, moqui_lib::error::Error> {
    std::fs::canonicalize(dir)
        .map_err(|err| moqui_lib::error::Error::new(format!("could not resolve {}", dir.display())).with_source(err))
}

fn dispatch_load(flags: &LoadFlags) -> Result<LoadReport, moqui_lib::error::Error> {
    logging::install();
    let (runtime, framework) = runtime_framework_dirs();
    let cluster = runtime.join("db/embedded");
    load_data(&runtime, &framework, &cluster, flags)
}

/// Open the log files in `logging@dir` and say where they are.
fn log_files_attached(factory: &moqui_core::context::ExecutionContextFactory) {
    match logging::attach_files(factory.runtime_dir(), Some(factory)) {
        Some(dir) => tracing::info!("Writing log files moqui.log and moqui-error.log in {}", dir.display()),
        None => tracing::info!("Not writing log files, the logging dir is empty or could not be opened"),
    }
}

fn dispatch_types(args: &[String]) -> Result<(), moqui_lib::error::Error> {
    logging::install();
    let (runtime, framework) = runtime_framework_dirs();
    let out = types::parse_types_args(args, &runtime)?;
    println!("{}", types::write_types(&runtime, &framework, &out)?);
    Ok(())
}

fn dispatch_lint(path: Option<&str>) -> Result<(), moqui_lib::error::Error> {
    let owned = path.map(std::path::PathBuf::from);
    let paths: Vec<std::path::PathBuf> = owned.into_iter().collect();
    // A factory with no threads and no database, for the artifacts only as the other commands that read files boot
    // (devtools_cmd::model_only_in), entered so a `type="rust"` location a linked component binds resolves as it does in
    // a server. With no runtime to boot (a lone file), only the built-in locations resolve.
    let (runtime, framework) = runtime_framework_dirs();
    let booted = moqui_core::context::ExecutionContextFactory::boot_with_options(
        &runtime,
        &framework,
        moqui_core::context::BootOptions {
            artifacts_only: true,
            ..moqui_core::context::BootOptions::default()
        },
    );
    let checked = match booted {
        Ok(factory) => {
            let context = factory.new_context();
            let _entered = context.enter();
            moqui_core::service::check_with_notes(&paths)
        }
        Err(err) => {
            tracing::warn!("Linting without a factory, so only built-in rust service locations resolve: {err}");
            moqui_core::service::check_with_notes(&paths)
        }
    };
    let (failures, notes) = checked.map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    for note in &notes {
        println!("{note}");
    }
    for failure in &failures {
        println!("{failure}");
    }
    if failures.is_empty() {
        return Ok(());
    }
    Err(moqui_lib::error::Error::new(format!(
        "{} service expression(s) failed lint",
        failures.len()
    )))
}

/// `lint --screens --qvt-static`: the compatibility report of every screen for server-static qvt. It does not fail the process, since a
/// report is information and no screen is marked yet.
fn dispatch_lint_qvt_static(report: Option<&str>) -> Result<(), moqui_lib::error::Error> {
    let (runtime, framework) = runtime_framework_dirs();
    let reports = qvt_report::qvt_static_reports(&runtime, &framework)?;
    let text = qvt_report::render_reports(&reports);
    match report {
        Some(path) => std::fs::write(path, &text).map_err(|err| moqui_lib::error::Error::new(format!("{path}: {err}"))),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

fn dispatch_lint_screens(report: Option<&str>) -> Result<(), moqui_lib::error::Error> {
    let (runtime, framework) = runtime_framework_dirs();
    let roots = qvt_report::component_roots(&runtime, &framework);
    let screens =
        moqui_devkit::screen_lint::lint_screens(&roots).map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    let text = screens.render();
    match report {
        Some(path) => {
            std::fs::write(path, &text).map_err(|err| moqui_lib::error::Error::new(format!("{path}: {err}")))?
        }
        None => print!("{text}"),
    }
    let failures = screens.failures();
    for failure in &failures {
        println!("{failure}");
    }
    if failures.is_empty() {
        return Ok(());
    }
    Err(moqui_lib::error::Error::new(format!(
        "{} screen expression(s) failed lint",
        failures.len()
    )))
}

/// `moqui lint --report-defaults [report-file]`: the sites where the form defaults of Big-Reviews1 4.3 answer otherwise
/// with the new defaults than with the old ([`moqui_devkit::form_defaults`]), paths relative to the working directory.
fn dispatch_report_defaults(report: Option<&str>) -> Result<(), moqui_lib::error::Error> {
    let (runtime, framework) = runtime_framework_dirs();
    let roots = qvt_report::component_roots(&runtime, &framework);
    let found = moqui_devkit::form_defaults::report_defaults(&roots)
        .map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    let base = std::env::current_dir().unwrap_or_default();
    let text = found.render(&base);
    match report {
        Some(path) => std::fs::write(path, &text).map_err(|err| moqui_lib::error::Error::new(format!("{path}: {err}"))),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

/// `name=value` arguments for [`load_data`], matching `Moqui.loadData`.
///
/// `data_types` is `None` when `types` was omitted. That selects `seed`, `seed-initial`, and `install`.
/// An empty list, or a list containing `all`, selects every data type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadFlags {
    pub data_types: Option<Vec<String>>,
    pub components: Vec<String>,
    pub location: Option<String>,
    /// `timeout` seconds. Each data file loads in one transaction with this timeout (600 seconds when not given).
    pub timeout_seconds: Option<u64>,
    pub raw: bool,
    pub disable_entity_eca: bool,
    pub disable_audit_log: bool,
    pub disable_fk_create: bool,
    pub disable_data_feed: bool,
    /// Load demo data into an instance whose purpose is production.
    pub confirm_demo_data: bool,
    /// Extra service files registered before the load. Not a CLI flag. The path must not contain `/service/`.
    pub service_files: Vec<std::path::PathBuf>,
    /// After the data, build a dev instance's artifact index into the database (moqui-devkit `index`). Not a CLI flag:
    /// a test snapshot keeps the index, so each spec's server starts with it and reads only the files changed since.
    pub build_artifact_index: bool,
}

/// Counts from one [`load_data`] call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadReport {
    pub records: u64,
    /// Each file that failed and why. The file's own transaction rolled back and the load went on with the next.
    pub failed_files: Vec<moqui_core::entity::load_feed::LoadFailure>,
    /// Startup loaded an empty database, requiring factory reinitialization.
    pub empty_db_loaded: bool,
    pub enumeration: i64,
    pub user_group_permission: i64,
    /// The tables were made, [`FIRST_TABLE`] among them, after `check_tables` and before any data file.
    pub tables_before_load: bool,
    /// How many times `UserSecurityChecks` ran during the load. The security ECAs fire on each
    /// `UserGroupMember` and `UserGroupPermission` write, so seed data makes this positive.
    pub security_checks: u64,
}

/// Parse `name=value` load arguments. This does not open a database.
///
/// # Errors
///
/// Returns an error when a token is not `name=value`, the name is unknown, or the value does not parse.
pub fn parse_load_args(args: &[impl AsRef<str>]) -> Result<LoadFlags, moqui_lib::error::Error> {
    let mut flags = LoadFlags::default();
    let mut seen = std::collections::BTreeSet::new();
    for arg in args {
        let arg = arg.as_ref();
        let Some((name, value)) = arg.split_once('=') else {
            return Err(moqui_lib::error::Error::new(format!(
                "load flag '{arg}' is not name=value"
            )));
        };
        if name.is_empty() {
            return Err(moqui_lib::error::Error::new("load flag name is empty"));
        }
        if !seen.insert(name.to_string()) {
            return Err(moqui_lib::error::Error::new(format!("duplicate load flag {name}")));
        }
        match name {
            "types" => flags.data_types = Some(split_csv(value)),
            "components" => flags.components = split_csv(value),
            "location" => {
                if value.is_empty() {
                    return Err(moqui_lib::error::Error::new("location is empty"));
                }
                flags.location = Some(value.to_string());
            }
            "timeout" => flags.timeout_seconds = Some(parse_timeout(value)?),
            "raw" => flags.raw = parse_bool(name, value)?,
            "disableEntityEca" => flags.disable_entity_eca = parse_bool(name, value)?,
            "disableAuditLog" => flags.disable_audit_log = parse_bool(name, value)?,
            "disableFkCreate" => flags.disable_fk_create = parse_bool(name, value)?,
            "disableDataFeed" => flags.disable_data_feed = parse_bool(name, value)?,
            "confirmDemoData" => flags.confirm_demo_data = parse_bool(name, value)?,
            _ => return Err(moqui_lib::error::Error::new(format!("unknown load flag {name}"))),
        }
    }
    Ok(flags)
}

fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_bool(name: &str, value: &str) -> Result<bool, moqui_lib::error::Error> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "y" | "yes" | "1" => Ok(true),
        "false" | "n" | "no" | "0" => Ok(false),
        _ => Err(moqui_lib::error::Error::new(format!(
            "load flag {name} value '{value}' is not a boolean"
        ))),
    }
}

fn parse_timeout(value: &str) -> Result<u64, moqui_lib::error::Error> {
    value.trim().parse::<u64>().map_err(|_| {
        moqui_lib::error::Error::new(format!("timeout value '{value}' is not an integer number of seconds"))
    })
}

fn load_options(flags: &LoadFlags) -> moqui_core::entity::load_feed::LoadOptions {
    let data_types = match &flags.data_types {
        None => ["seed", "seed-initial", "install"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        Some(types) if types.is_empty() || types.iter().any(|kind| kind == "all") => Vec::new(),
        Some(types) => types.clone(),
    };
    moqui_core::entity::load_feed::LoadOptions {
        data_types,
        components: flags.components.clone(),
        only_create: false,
        dummy_fks: false,
        disable_fk_create: flags.raw || flags.disable_fk_create,
        timeout: flags.timeout_seconds.map(std::time::Duration::from_secs),
        restrict_sensitive_entities: false,
        demo_data: if flags.confirm_demo_data {
            moqui_core::entity::load_feed::DemoData::Confirmed
        } else {
            moqui_core::entity::load_feed::DemoData::Ask
        },
        ..Default::default()
    }
}

/// Demo data in the load of `locations` into a production instance that nobody confirmed: `moqui load` ends with a warning
/// that names its accounts before anything loads, and the first start of a server, with nobody to ask, leaves it out
/// and says so in the log.
#[cfg(any(feature = "postgres", feature = "mysql"))]
fn ask_for_demo_data(
    facade: &moqui_core::entity::EntityFacade,
    locations: &[&String],
    options: &mut moqui_core::entity::load_feed::LoadOptions,
    startup: bool,
) -> Result<(), moqui_lib::error::Error> {
    let found = moqui_core::entity::load_feed::demo_data_to_confirm(options, || {
        for location in locations {
            // a file that does not read is reported by the load itself
            let _ = moqui_core::entity::load_feed::load_entity_data(facade, location, options);
        }
        Ok(())
    })?;
    let Some(found) = found else {
        return Ok(());
    };
    let warning = found.warning();
    if startup {
        tracing::warn!("{warning} It is not loaded at the first start: tools@demo-data-confirmed=true in the conf of a demo server loads it");
        options.demo_data = moqui_core::entity::load_feed::DemoData::LeftOut;
        return Ok(());
    }
    Err(moqui_lib::error::Error::new(format!(
        "{warning} Nothing was loaded. Add confirmDemoData=true to load it, or name the data types to load without demo (types=seed,seed-initial,install)"
    )))
}

/// Where a datasource's database is, for the log: the embedded cluster's directory, or the server the conf names.
fn datasource_target(conf: &moqui_core::entity::datasource::DatasourceConf, cluster_dir: &std::path::Path) -> String {
    use moqui_core::entity::datasource::DatasourceKind;
    match conf.kind {
        DatasourceKind::Embedded => format!("cluster directory {}", cluster_dir.display()),
        DatasourceKind::Postgres | DatasourceKind::Mysql => format!(
            "server {}{}/{}{}",
            conf.host,
            conf.port.map(|port| format!(":{port}")).unwrap_or_default(),
            conf.database,
            if conf.tls { " (TLS)" } else { "" }
        ),
    }
}

/// Boot, create framework tables, and load data into a fresh embedded cluster at `cluster_dir`.
///
/// The same path serves startup empty-db load and `moqui load`. `location` replaces the conf list.
/// With no `types` and no `location`, an empty `moqui.basic.Enumeration` table loads `seed`,
/// `seed-initial`, and `install`. The factory is dropped, and its worker pool joined, before the
/// postmaster this call started is stopped.
///
/// # Errors
///
/// Returns an error when the build has no embedded Postgres, boot fails, a table cannot be created,
/// or the one file `location` names fails. A file that fails among others is in [`LoadReport::failed_files`].
pub fn load_data(
    runtime_dir: impl AsRef<std::path::Path>,
    framework_dir: impl AsRef<std::path::Path>,
    cluster_dir: impl AsRef<std::path::Path>,
    flags: &LoadFlags,
) -> Result<LoadReport, moqui_lib::error::Error> {
    #[cfg(any(feature = "postgres", feature = "mysql"))]
    {
        load_embedded(
            runtime_dir.as_ref(),
            framework_dir.as_ref(),
            cluster_dir.as_ref(),
            flags,
        )
    }
    #[cfg(not(any(feature = "postgres", feature = "mysql")))]
    {
        let _ = (runtime_dir, framework_dir, cluster_dir, flags);
        Err(moqui_lib::error::Error::new("embedded postgres is not in this build"))
    }
}

/// Set by the `moqui load` command: a load on a production runtime with no seal yet, and no crypt pass the conf or the
/// environment gives, is refused (plans/archive/Sealed-Secrets.md S4): its encrypted fields would have no key to be written
/// under. A program that loads through [`load_data`] (a test) gets the refusal at its first encrypted field instead.
static REFUSE_UNSEALED_LOAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(any(feature = "postgres", feature = "mysql"))]
fn load_embedded(
    runtime_dir: &std::path::Path,
    framework_dir: &std::path::Path,
    cluster_dir: &std::path::Path,
    flags: &LoadFlags,
) -> Result<LoadReport, moqui_lib::error::Error> {
    create_dir(runtime_dir)?;
    embedded_checksum::verify(runtime_dir)?;
    embedded_files::ensure_runtime(runtime_dir, framework_dir)?;
    create_dir(cluster_dir)?;
    let runtime_dir = canonical_dir(runtime_dir)?;
    let framework_dir = canonical_dir(framework_dir)?;
    // The factory boots first: its default properties name the datasource. It is dropped, and its
    // worker pool joined, before the database closes.
    let started = std::time::Instant::now();
    tracing::info!(
        "Loading data, runtime directory {}, framework directory {}",
        runtime_dir.display(),
        framework_dir.display()
    );
    let options = moqui_core::context::BootOptions {
        test_confs: TEST_CONFS.load(std::sync::atomic::Ordering::Relaxed),
        ..moqui_core::context::BootOptions::default()
    };
    let factory =
        moqui_core::context::ExecutionContextFactory::boot_with_options(&runtime_dir, &framework_dir, options)
            .map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    if REFUSE_UNSEALED_LOAD.load(std::sync::atomic::Ordering::SeqCst)
        && moqui_core::seal::secrets::unsealed_without_crypt_pass(&factory)
    {
        return Err(moqui_lib::error::Error::new(
            "moqui load refuses a production runtime with no seal yet: start the server and run `moqui operator init` \
             first (the load's encrypted fields need the crypt pass the seal keeps), or give entity-facade@crypt-pass \
             in the environment (plans/archive/Sealed-Secrets.md S4)",
        ));
    }
    log_files_attached(&factory);
    embedded_files::check(&factory, false);
    let opened_at = std::time::Instant::now();
    let opened = crate::db::entity_db::transactional_conf(&factory).and_then(|conf| {
        let passwords = crate::db::entity_db::embedded_passwords(&factory, &conf, cluster_dir)?;
        let pool = load_pool(&conf.pool);
        let install = crate::db::embedded::shared_install_dir(&runtime_dir, cluster_dir);
        tracing::info!(
            "Opening DataSource transactional, database {}, max pool {}, {}",
            conf.dialect,
            pool.max,
            datasource_target(&conf, cluster_dir)
        );
        let connections = pool.max + crate::db::entity_facade::embedded_group_pool_max(&factory);
        crate::db::entity_db::open(conf, cluster_dir, passwords, &install, connections).map(|db| (db, pool))
    });
    if opened.is_ok() {
        tracing::info!(
            "DataSource transactional opened in {:.3} seconds",
            opened_at.elapsed().as_secs_f64()
        );
    }
    let (db, pool) = match opened {
        Ok(opened) => opened,
        Err(err) => {
            drop(factory);
            return Err(err);
        }
    };
    let outcome = load_with_factory(&factory, &framework_dir, &db, pool, flags);
    drop(factory);
    drop(db);
    if let Ok(report) = &outcome {
        tracing::info!(
            "Loaded [{}] records in {} seconds.",
            report.records,
            started.elapsed().as_secs()
        );
    }
    outcome
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
fn load_with_factory(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    framework_dir: &std::path::Path,
    db: &crate::db::entity_db::EntityDb,
    pool: moqui_core::transaction::PoolConfig,
    flags: &LoadFlags,
) -> Result<LoadReport, moqui_lib::error::Error> {
    let entity_started = std::time::Instant::now();
    let facade = crate::db::entity_facade::open_entity_facade_for_db(factory, db, pool)?;
    crate::db::entity_facade::attach(factory, facade.clone());
    let merged = moqui_lib::node::MNode::parse_shared("moqui-conf", &factory.conf_text()).ok();
    crate::db::entity_facade::apply_datasource_conf(&facade, &db.conf, merged.as_ref());
    tracing::info!(
        "Entity Facade initialized in {:.3} seconds",
        entity_started.elapsed().as_secs_f64()
    );
    // Feeds index through search when it is up; a load still runs when it is not.
    let _search = match crate::search::attach_search(factory, &facade, db.is_postgres()) {
        Ok(store) => {
            tracing::info!("Search attached for this load, data feeds will index documents");

            monitor::install(factory);
            Some(store)
        }
        Err(err) => {
            tracing::warn!("Search is not available during this load, data feeds will not index documents: {err}");
            None
        }
    };
    // the embedders of the entities' vector fields (docs/data/Vector-Search.md); a profile with none takes search's
    crate::search::attach_vector_embedders(factory, &facade);
    factory.init_tools().map_err(moqui_lib::error::Error::from)?;
    // Data-loading services may issue documents, including work delivered by their commit workers.
    let _pdf = install_pdf(factory);
    let context = factory.new_context();
    let entered = context.enter();
    let authz = context.disable_authz();
    let outcome = load_in_context(
        framework_dir,
        &facade,
        flags,
        &component_data_locations(factory, flags),
        false,
        db.conf.startup_add_missing,
    );
    drop(authz);
    drop(entered);
    drop(context);
    // The data feed indexes on service workers after each commit; let that work finish before the database closes, so it
    // is not cut off mid-statement. Rows it does not deliver stay pending for the feed job either way.
    wait_for_workers(factory, std::time::Duration::from_secs(120));
    if flags.build_artifact_index && outcome.is_ok() {
        build_artifact_index(factory);
    }
    drop(facade);
    outcome
}

/// A dev instance's artifact index, built into the database a load filled ([`LoadFlags::build_artifact_index`]). A
/// failure is logged and the load stands: a server builds the index at its first use as it would have.
fn build_artifact_index(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>) {
    if !moqui_devkit::index::enabled(factory) {
        return;
    }
    let started = std::time::Instant::now();
    match moqui_devkit::index::build(factory) {
        Ok(report) => tracing::info!(
            "Artifact index built into the loaded database in {:.1}s: {} files, {} artifacts",
            started.elapsed().as_secs_f64(),
            report.files,
            report.artifacts
        ),
        Err(err) => tracing::error!(
            "Artifact index: not built into the loaded database, a server builds it at first use: {err}"
        ),
    }
}

/// Wait until the service workers have nothing running or queued, or `limit` passes.
fn wait_for_workers(factory: &moqui_core::context::ExecutionContextFactory, limit: std::time::Duration) {
    let deadline = std::time::Instant::now() + limit;
    loop {
        let status = factory.service_pools().status();
        if status.active == 0 && status.queued == 0 {
            return;
        }
        if std::time::Instant::now() >= deadline {
            tracing::warn!(
                "Service workers still busy after {}s ({} running, {} queued); continuing shutdown",
                limit.as_secs(),
                status.active,
                status.queued
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A load's pool is the conf's, opened lazily (`min` 0). Its data feed runs on the service workers, each of which can
/// hold a connection and park another for a `force-new` call, so the load needs the same room the server checks for
/// at startup (`check_serve_caps`); a small fixed pool ran out on Mantle's demo data.
#[cfg(any(feature = "postgres", feature = "mysql"))]
fn load_pool(conf: &moqui_core::transaction::PoolConfig) -> moqui_core::transaction::PoolConfig {
    moqui_core::transaction::PoolConfig { min: 0, ..conf.clone() }
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[derive(Clone)]
enum ListenBind {
    Address(std::net::SocketAddr),
    Property,
    /// No HTTP or cluster port: reached in process only ([`Server::in_process`]).
    None,
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn start_server_in(
    runtime_dir: std::path::PathBuf,
    framework_dir: std::path::PathBuf,
    cluster_dir: std::path::PathBuf,
    bind: ListenBind,
) -> Result<Server, moqui_lib::error::Error> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("moqui-http".to_string())
        .spawn(move || serve_thread(runtime_dir, framework_dir, cluster_dir, bind, stop_rx, ready_tx))
        .map_err(|err| moqui_lib::error::Error::new("http server thread did not start").with_source(err))?;
    match ready_rx.recv() {
        Ok(Ok(bound)) => Ok(Server {
            address: bound.http,
            https_address: bound.https,
            factory: Some(bound.factory),
            posts: bound.posts,
            in_process: Some(bound.in_process),
            stop: Some(Box::new(move || drop(stop_tx))),
            thread: Some(thread),
        }),
        Ok(Err(message)) => Err(thread_failure(thread, &message)),
        Err(_) => Err(thread_failure(thread, "http server stopped before it bound a port")),
    }
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn thread_failure(
    thread: std::thread::JoinHandle<Result<(), moqui_lib::error::Error>>,
    fallback: &str,
) -> moqui_lib::error::Error {
    match thread.join() {
        Ok(Err(err)) => err,
        Err(_) => moqui_lib::error::Error::new(format!("http server thread panicked: {fallback}")),
        Ok(Ok(())) => moqui_lib::error::Error::new(fallback),
    }
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn serve_thread(
    runtime_dir: std::path::PathBuf,
    framework_dir: std::path::PathBuf,
    cluster_dir: std::path::PathBuf,
    bind: ListenBind,
    stop: tokio::sync::oneshot::Receiver<()>,
    ready_tx: std::sync::mpsc::Sender<Result<http::ListenReport, String>>,
) -> Result<(), moqui_lib::error::Error> {
    let mut ready = Ready { tx: Some(ready_tx) };
    // booting: a signal from here until the listener serves ends the process (the operator socket's handler)
    #[cfg(unix)]
    operator::set_serving(false);
    let process = match boot_server(&runtime_dir, &framework_dir, &cluster_dir, &bind) {
        Ok(process) => process,
        Err(err) => {
            ready.fail(&err);
            return Err(err);
        }
    };
    // a web setting that does not parse is the listener's own Failed or Off row, and the start goes on
    // (plans/archive/Runtime-Config.md §6); the address read here is only for the warnings below
    let address = listen_address(&bind, &moqui_core::context::conf_env::webroot_setting).unwrap_or_else(|err| {
        tracing::warn!("The web listeners' settings: {err}");
        None
    });
    let factory = process
        .factory
        .clone()
        .ok_or_else(|| moqui_lib::error::Error::new("http server has no factory"))?;
    // what uploads cut short by a stop left behind
    moqui_core::web::multipart::Spool::under(factory.runtime_dir()).sweep();
    // The dev file watcher (plans/archive/design-dev-aide.md 6.3) for the server a `moqui` run starts, not one a test starts on
    // a port of its own: on a dev instance a changed file reloads what it defines.
    #[cfg(feature = "devtools")]
    if matches!(bind, ListenBind::Property) {
        moqui_devkit::watch::start(&factory);
    }
    // A build with the dev tools (the default release package) on a production instance: they stay off there, since
    // they open only on a dev instance, but a production image is built without them (SEC-OUT-14, docs/Run-Deploy.md)
    #[cfg(feature = "devtools")]
    if matches!(bind, ListenBind::Property) && moqui_core::web::is_production() {
        tracing::warn!(
            "this binary is the {} package with the development tools (the file watcher, Dev AIDE): they stay off on \
             a production instance, but a production image leaves them out (./moq build --enterprise, or Maximal \
             without the devtools feature; docs/Run-Deploy.md, Production checklist)",
            build_package()
        );
    }
    // The artifact index (plans/archive/design-dev-aide.md 7.1) of the same server, built in the background; a test's server
    // builds it at first use.
    if matches!(bind, ListenBind::Property) {
        moqui_devkit::index::start(&factory);
    }
    // A dev instance's demo accounts have known passwords, and the dev-aide gives its users code execution as this
    // process's user (plans/archive/design-dev-aide.md 15): say so when a web listener that is turned on (HTTP, HTTPS, or
    // both, on the address they share) is reachable from other machines.
    let https_on = matches!(bind, ListenBind::Property)
        && moqui_core::context::conf_env::switch_on(&moqui_core::context::conf_env::webroot_setting(
            "https-listen-enabled",
        ));
    let exposed = address.filter(|address| !address.ip.is_loopback()).and_then(|address| {
        let ip = address.ip;
        match (address.http_port.is_some(), https_on) {
            (true, true) => Some(format!("the HTTP and HTTPS listeners on {ip} are")),
            (true, false) => Some(format!("the HTTP listener on {ip} is")),
            (false, true) => Some(format!("the HTTPS listener on {ip} is")),
            (false, false) => None,
        }
    });
    if let Some(exposed) = exposed.filter(|_| moqui_core::devtools::is_dev_instance()) {
        warn_reachable_dev_instance(&factory, &exposed);
    }
    // While no account exists, the setup secret that creates the first administrator from another machine (SEC-WEB-08)
    if !matches!(bind, ListenBind::None) {
        moqui_core::user::log_initial_admin_setup(&factory);
        moqui_core::user::log_sign_in_settings(&factory);
    }
    // Encrypted values left in a format of Moqui Java, which are refused by default: an error names the setting and the
    // rewrap. In the background, and not for a server a test starts on a port of its own.
    if !matches!(bind, ListenBind::Address(_)) {
        if let Some(facade) = factory.entity() {
            if let Err(err) = moqui_core::seal::v2_only::start_old_values_check(facade) {
                tracing::warn!("The check for encrypted values in a format of Moqui Java did not start: {err}");
            }
        }
    }
    // the topics peers posted, over the cluster port (open or not now) or the SSH channel
    let posts = std::sync::Arc::clone(&process.cluster_posts);
    // the web listeners start and stop through the registry too, inside the listen below
    let registry = process
        .listeners
        .clone()
        .ok_or_else(|| moqui_lib::error::Error::new("http server has no listener registry"))?;
    let sender = ready.handoff()?;
    let runtime = process
        .runtime
        .as_ref()
        .ok_or_else(|| moqui_lib::error::Error::new("http server has no runtime"))?;
    // The HTTPS listener's TLS material, whenever there is a web bind, so HTTPS can be turned on while the server runs
    // (plans/archive/Runtime-Config.md §3.3): one that does not build leaves HTTPS Off, saying so, and the start goes on. An
    // instance that is not a dev one makes a self-signed certificate while HTTPS is on, naming only localhost and the
    // loopback addresses, so a scan learns no name the server serves.
    let https = if matches!(bind, ListenBind::None) {
        None
    } else {
        match tls::material(&runtime_dir) {
            Ok(material) => Some(material),
            Err(err) => {
                tracing::error!("The HTTPS listener has no TLS settings, it stays off: {err}");
                None
            }
        }
    };
    // The certificates the listener serves, for the resource readings: when each expires (System home, the gauge).
    if https.is_some() {
        let cert_dir = runtime_dir.join("cert");
        moqui_core::context::resources::set_certificate_source(
            &factory,
            std::sync::Arc::new(move || tls::certificate_expiries(&cert_dir)),
        );
    }
    // `moqui operator seal` stops the listener as a stop does (plans/archive/Sealed-Secrets.md §3.5); sealed already, while the
    // database opened and the data loaded, the listener does not open at all
    #[cfg(unix)]
    let (stop, _seal_watch) = operator::stop_on_seal(runtime, factory.runtime_dir(), stop);
    #[cfg(unix)]
    if operator::sealed_now(factory.runtime_dir()) {
        tracing::warn!("Sealed while the server started: the listener stays closed");
        return Ok(());
    }
    // the listener's signal streams, registered before it says it serves: from then on the operator socket leaves the
    // first signal to it, so one that came before its shutdown task ran would otherwise be lost
    let termination = {
        let _entered = runtime.enter();
        http::Termination::listen()
    };
    #[cfg(unix)]
    operator::set_serving(true);
    let listened = runtime.block_on(http::listen(factory, https, posts, registry, stop, termination, sender));
    // still serving for the operator socket's signal handler, which must not end the process now: the signal that
    // stopped the listener (or a restart's, or a seal's stop) is shutting the server down, and its embedded Postgres
    // stops with it. Ending here would leave the postmaster running. The next boot sets it back.
    tracing::info!("HTTP listener stopped, shutting down");
    if let Some(factory) = process.factory.as_ref() {
        moqui_core::web::servlet::stopping(factory);
        if let Err(err) = factory.flush_sessions() {
            let err = moqui_lib::error::Error::new(err.to_string());
            if listened.is_ok() {
                return Err(err);
            }
            tracing::warn!("Session flush failed: {err}");
        } else {
            tracing::info!("Sessions flushed");
        }
    }

    listened
}

/// The warning of a dev instance other machines reach: its web listener (`exposed`, "the HTTPS listener on 0.0.0.0 is")
/// is not on the loopback address, where the dev conf has it. The demo data's accounts and, where Dev AIDE is loaded,
/// what its users can do are named; a team dev server (`dev-aide@shared`) is reached by design and is told what is off.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn warn_reachable_dev_instance(factory: &moqui_core::context::ExecutionContextFactory, exposed: &str) {
    let dev_aide = factory
        .components()
        .iter()
        .any(|component| component.name == "dev-aide");
    let shared = dev_aide && factory.conf_setting("dev-aide", "shared") == "true";
    tracing::warn!(
        "This is a dev instance and {exposed} not bound to the loopback address, so other machines can reach it. The \
         demo data's accounts have known passwords{}. {}",
        if dev_aide {
            ", and anyone who can sign in with a Dev AIDE permission can run code as this server's user"
        } else {
            ""
        },
        if shared {
            "Disable those accounts or change their passwords"
        } else {
            "Set the webroot webapp's http-bind to 127.0.0.1, or disable those accounts or change their passwords first"
        }
    );
    if shared {
        tracing::info!(
            "Dev AIDE in shared mode (a team dev server): network git commands are off until an admin enables them"
        );
    }
}

/// The web bind address and optional HTTP port, shared by listener startup and the preflight checks.
#[cfg(feature = "axum")]
#[derive(Clone, Copy)]
struct WebBind {
    ip: std::net::IpAddr,
    http_port: Option<u16>,
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn listen_address(
    bind: &ListenBind,
    webroot: &dyn Fn(&str) -> String,
) -> Result<Option<WebBind>, moqui_lib::error::Error> {
    match bind {
        ListenBind::None => Ok(None),
        ListenBind::Address(address) => Ok(Some(WebBind {
            ip: address.ip(),
            http_port: Some(address.port()),
        })),
        ListenBind::Property => {
            // the listener's switch and its own port (plans/archive/Runtime-Config.md §3.2); http-port is the port of the URLs
            // the server writes, which it no longer follows
            let http_port = if moqui_core::context::conf_env::switch_on(&webroot("http-listen-enabled")) {
                Some(web_listen_port("http-listen-port", &webroot("http-listen-port"))?)
            } else {
                None
            };
            Ok(Some(WebBind {
                ip: web_bind_ip(&webroot("http-bind"))?,
                http_port,
            }))
        }
    }
}

/// The webroot webapp's `http-bind` `host`: the address the web listeners listen on, every address when empty
/// (127.0.0.1 keeps a dev instance local); `http-host` stays the host name of the URLs the server writes.
///
/// # Errors
///
/// When it is not an IP address (or `localhost`).
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
pub(crate) fn web_bind_ip(host: &str) -> Result<std::net::IpAddr, moqui_lib::error::Error> {
    match host.trim() {
        "" => Ok(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
        "localhost" => Ok(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
        text => text.parse().map_err(|_| {
            moqui_lib::error::Error::new(format!("the webroot webapp's http-bind {text} is not an IP address"))
        }),
    }
}

/// A web listener's written port `text` (`name`, for the message): digits, 0 for one of the kernel's choosing.
///
/// # Errors
///
/// When it is not a port, empty included (a retired value the boot refuses by name; plans/archive/Runtime-Config.md §8.2).
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
pub(crate) fn web_listen_port(name: &str, text: &str) -> Result<u16, moqui_lib::error::Error> {
    text.trim().parse().map_err(|_| {
        moqui_lib::error::Error::new(format!("the webroot webapp's {name} \"{}\" is not a port", text.trim()))
    })
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn boot_server(
    runtime_dir: &std::path::Path,
    framework_dir: &std::path::Path,
    cluster_dir: &std::path::Path,
    bind: &ListenBind,
) -> Result<ServeProcess, moqui_lib::error::Error> {
    let ports = port_check::hook(bind.clone());
    boot_server_factory(
        runtime_dir,
        framework_dir,
        cluster_dir,
        true,
        Listeners::All(ports, bind.clone()),
    )
}

/// What a boot opens to the network. `moqui tui` on its own runtime opens nothing: no HTTP, SSH, cluster or SMTP port,
/// and it joins no cluster, so it starts where a server already holds those ports and stays a tool of one user. `All`
/// carries the port check that runs before the framework is built.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
#[derive(Clone)]
enum Listeners {
    /// The port check, and the bind the listeners start for: the cluster port may open (as `cluster-member@listen`
    /// says) unless it is [`ListenBind::None`], a node reached in process only.
    All(moqui_core::context::BeforeInit, ListenBind),
    None,
}

/// Set by the binary's server on a host with no Unix socket (plans/archive/Sealed-Secrets.md §3.3): its boots open the seal with
/// no operator, and a production server with no seal does not start.
#[cfg(all(not(unix), feature = "axum", any(feature = "postgres", feature = "mysql")))]
static NO_SOCKET_GATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set by `moqui test`: the load of its database and a server this process boots (`moqui test --serve`) merge each
/// component's `test/MoquiConf.xml`, as the test factory does ([`moqui_core::context::BootOptions::test_confs`]), so the
/// tables of the entities a test conf loads are made too.
#[cfg(any(feature = "postgres", feature = "mysql"))]
static TEST_CONFS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
fn boot_server_factory(
    runtime_dir: &std::path::Path,
    framework_dir: &std::path::Path,
    cluster_dir: &std::path::Path,
    check_empty_db: bool,
    listeners: Listeners,
) -> Result<ServeProcess, moqui_lib::error::Error> {
    use std::sync::Arc;

    let boot_started = std::time::Instant::now();
    create_dir(runtime_dir)?;
    embedded_checksum::verify(runtime_dir)?;
    embedded_files::ensure_runtime(runtime_dir, framework_dir)?;
    create_dir(cluster_dir)?;
    let runtime_dir = canonical_dir(runtime_dir)?;
    let framework_dir = canonical_dir(framework_dir)?;
    let cluster_dir = canonical_dir(cluster_dir)?;
    // The factory boots first: its default properties name the datasource. The database stays on
    // this thread, and its clients are dropped here, after the axum runtime. The factory logs the directories.
    register_build();
    tracing::info!("Built as {}", version_text());
    let options = moqui_core::context::BootOptions {
        before_init: match &listeners {
            Listeners::All(ports, _) => Some(std::sync::Arc::clone(ports)),
            Listeners::None => None,
        },
        test_confs: TEST_CONFS.load(std::sync::atomic::Ordering::Relaxed),
        // the gate before the database and every listener (plans/archive/Sealed-Secrets.md §3.3): the app that started
        // this node opens its seal (parent_seal), else the operator gate of the moqui binary's server; none boots
        // unattended
        #[cfg(unix)]
        unseal: parent_seal::hook().or_else(operator::hook),
        #[cfg(not(unix))]
        unseal: parent_seal::hook().or_else(|| {
            NO_SOCKET_GATE
                .load(std::sync::atomic::Ordering::SeqCst)
                .then(|| std::sync::Arc::new(moqui_core::seal::open_without_socket) as moqui_core::seal::UnsealHook)
        }),
        ..moqui_core::context::BootOptions::default()
    };
    let factory =
        moqui_core::context::ExecutionContextFactory::boot_with_options(&runtime_dir, &framework_dir, options)
            .map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    log_files_attached(&factory);
    embedded_files::check(&factory, true);
    // Tool checks before the database: which Chromium PDF uses, or why there is none.
    let pdf = install_pdf(&factory);
    let conf = crate::db::entity_db::transactional_conf(&factory)?;
    let passwords = crate::db::entity_db::embedded_passwords(&factory, &conf, &cluster_dir)?;
    // `(request cap + service cap) * 2` must fit in `max - reserve`; check_serve_caps below says so.
    let pool = conf.pool.clone();
    let install = crate::db::embedded::shared_install_dir(&runtime_dir, &cluster_dir);
    let db_started = std::time::Instant::now();
    tracing::info!(
        "Opening DataSource transactional, database {}, max pool {}, {}",
        conf.dialect,
        pool.max,
        datasource_target(&conf, &cluster_dir)
    );
    let connections = pool.max + crate::db::entity_facade::embedded_group_pool_max(&factory);
    let db = crate::db::entity_db::open(conf, &cluster_dir, passwords, &install, connections)?;
    tracing::info!(
        "DataSource transactional opened in {:.3} seconds",
        db_started.elapsed().as_secs_f64()
    );
    let entity_started = std::time::Instant::now();
    let facade = crate::db::entity_facade::open_entity_facade_for_db(&factory, &db, pool)?;
    crate::db::entity_facade::attach(&factory, facade.clone());
    let merged = moqui_lib::node::MNode::parse_shared("moqui-conf", &factory.conf_text()).ok();
    crate::db::entity_facade::apply_datasource_conf(&facade, &db.conf, merged.as_ref());
    tracing::info!(
        "Entity Facade initialized in {:.3} seconds",
        entity_started.elapsed().as_secs_f64()
    );
    // The overlay starts on the first enter_sim, inside the cluster directory, on the shared install.
    let sim = crate::db::sim::SimOverlay::install(&facade, &cluster_dir, Some(install));
    // Same policy as `load`: indexing runs when search is up, and the server still starts when it is not.
    let search = match crate::search::attach_search(&factory, &facade, db.is_postgres()) {
        Ok(store) => {
            monitor::install(&factory);
            Some(store)
        }
        Err(err) => {
            tracing::warn!("Search is not available, the server starts without indexing: {err}");
            None
        }
    };
    // the embedders of the entities' vector fields (docs/data/Vector-Search.md); a profile with none takes search's
    crate::search::attach_vector_embedders(&factory, &facade);
    #[cfg(feature = "embedded-postgres")]
    crate::db::backup::install(
        &facade,
        &db,
        search.as_ref().and_then(crate::search::SearchStore::tool_target),
        &runtime_dir,
    );
    // Telemetry exporters are attached before tool initialization so boot logs are retained.
    factory.init_tools().map_err(moqui_lib::error::Error::from)?;
    if search.is_some() {
        index_feeds_on_start_empty(&factory);
    }
    let load_started = std::time::Instant::now();
    let empty_db_loaded = if check_empty_db {
        let context = factory.new_context();
        let entered = context.enter();
        let authz = context.disable_authz();
        let flags = startup_load_flags(&factory.conf_text())?;
        let loaded = load_in_context(
            &framework_dir,
            &facade,
            &flags,
            &component_data_locations(&factory, &flags),
            true,
            db.conf.startup_add_missing,
        );
        drop(authz);
        drop(entered);
        drop(context);
        loaded?.empty_db_loaded
    } else {
        false
    };
    tracing::info!(
        "Table check and empty-db load finished in {:.3} seconds",
        load_started.elapsed().as_secs_f64()
    );
    // the files of components kept in the database that are not here (a new container, a member started after the
    // deploy), written out so the fresh factory loads them as at every start (plans/archive/Component-Deploy.md, Phase 4)
    let restored = if empty_db_loaded {
        0
    } else {
        moqui_devkit::deploy::git::restore(&factory)
    };
    if restored > 0 {
        tracing::warn!(
            "{restored} deployed components written from the database, re-initializing ExecutionContextFactory"
        );
    }
    if empty_db_loaded || restored > 0 {
        if empty_db_loaded {
            tracing::warn!("Data loaded into empty DB, re-initializing ExecutionContextFactory");
        }
        factory.flush_sessions().map_err(moqui_lib::error::Error::from)?;

        factory.shutdown();
        // the fresh factory installs its own engine; this one is stopped first, so its guard cannot remove that one
        {
            let _pdf = pdf;
        }
        drop(factory);
        drop(search);
        drop(facade);
        drop(sim);
        drop(db);
        // As Java's dynamicInit, construct a fresh factory without running checkEmptyDb again.
        return boot_server_factory(&runtime_dir, &framework_dir, &cluster_dir, false, listeners);
    }
    moqui_core::service::check_serve_caps(&factory).map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    factory
        .start_request_pool()
        .map_err(|err| moqui_lib::error::Error::new(err.to_string()))?;
    tracing::info!("Request pool started");
    // Empty cluster-member@https-port listens on 8444. 0 is ephemeral for tests.
    moqui_core::notify::install();
    // scripts' calls to a PASS authority over gRPC (plans/archive/Edge-Node.md §5.5), with or without listeners
    let pass_sender = install_pass_sender();
    let bind = match &listeners {
        Listeners::All(_, bind) => bind.clone(),
        Listeners::None => {
            tracing::info!(
                "Moqui Framework initialized in {:.3} seconds, with no listeners",
                boot_started.elapsed().as_secs_f64()
            );
            startup_report::log(&factory, "", false);
            return Ok(ServeProcess {
                runtime: None,
                pdf: Some(pdf),
                pass_sender: Some(pass_sender),
                listeners: None,
                cluster_posts: Arc::default(),
                notify_listener: None,
                factory: Some(factory),
                search,
                facade: Some(facade),
                sim: Some(sim),
                db: Some(db),
            });
        }
    };
    // The listeners start and stop through the registry (plans/archive/Runtime-Config.md §3.1), in staged passes between the
    // boot work below. It is made here, after the empty-database re-boot, so it belongs to the factory that serves.
    let cluster_posts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let registry = listeners::Registry::new(
        Arc::clone(&factory),
        listeners::BootInputs {
            bind,
            runtime_dir: runtime_dir.clone(),
            cluster_posts: Arc::clone(&cluster_posts),
        },
    );
    listeners::add_boot_entries(&registry);
    // the cluster port follows this member's cluster under `auto` (plans/archive/Runtime-Config.md §3.5): told from the
    // cluster's start on
    listeners::follow_cluster_membership(&registry);
    // The SSH server binds before the member row is written: with moqui_conf__cluster_member__transport=ssh the row carries its address
    // and host key. A failed bind is a Failed row and the boot goes on (plans/archive/Runtime-Config.md §6); the ssh transport
    // then fails the cluster's start, which needs the address.
    registry.run(
        listeners::Scope::Stage(listeners::Stage::BeforeCluster),
        moqui_core::listeners::Cause::Boot,
    )?;
    // One sender for every transport: a peer's base URL picks HTTPS, SSH, or Postgres NOTIFY.
    cluster_notify::install_sender(&factory, db.is_postgres())?;
    let notify_listener = cluster_notify::listen_if_configured(&factory, &db, Arc::clone(&cluster_posts))?;
    // The skill files into their rows before the cluster starts, as the seed data is loaded: a write after the start
    // sends, which reads the member list, and while that list says no peers nothing is queued until the next tick.
    #[cfg(feature = "llm")]
    if let Some(facade) = factory.entity() {
        moqui_llm::skills::sync::ensure_synced(&factory, &facade);
    }
    // the data of a component a load left for this start (System › Components, plans/archive/Component-Deploy.md), as the
    // seed data is loaded before the cluster starts
    moqui_devkit::deploy::load::load_pending(&factory);
    // a purpose component new to this database (the dev components after a switch to dev): its data on a dev instance
    moqui_devkit::deploy::load::load_new_purpose_components(&factory);
    // the deploys and updates of components kept in the database that other cluster members make
    moqui_devkit::deploy::git::install(&factory);
    // this member's own edge key on its row from the row's first write, so its edge node never reads it live without one
    #[cfg(feature = "edge")]
    edge_link::member_key::MemberKey::publish_before_start(&factory);
    moqui_core::cluster::start(&factory).map_err(moqui_lib::error::Error::from)?;
    // rows still under the keys from before a new root key, once this member sees the cluster's others
    moqui_core::seal::settle::start(&factory);
    if let Some(instance) = moqui_core::cluster::instance_id(&factory) {
        moqui_core::telemetry::for_factory(&factory).set_instance_id(instance);
    }
    if let Err(error) = moqui_report::record_release(&factory) {
        tracing::warn!(%error, "could not record release annotation");
    }
    // the mail client's IMAP IDLE workers, started on the scheduler's tick (email-client idle-enabled)
    #[cfg(feature = "imap")]
    moqui_mail::start_idle(&factory);
    // the node's DKIM key is made into runtime/.env when first needed; on an edge node with the MTA in moqui, its MX
    // delivery (plans/archive/Edge-Node.md §5.4, E5b)
    #[cfg(feature = "imap")]
    {
        moqui_mail::auth::enable_key_generation(factory.runtime_dir().join(".env"));
        moqui_mail::mx::start(&factory);
    }
    #[cfg(all(feature = "code", feature = "llm"))]
    crate::agentws_native::install(&factory);
    // the agent run engine: the lease keeper and the recovery sweep, after the cluster so leases name its instance
    #[cfg(feature = "llm")]
    moqui_llm::start(&factory);
    // the chat bridges' delivery worker (plans/archive/Comms-Framework.md §4.1), after the cluster so its leases name the instance;
    // its first round picks up what a crash left
    moqui_core::service::chat_bridge::start(&factory);
    // the chat push worker (plans/archive/Comms-Messaging.md §7.3), the same way: its first round takes what a crash left
    moqui_core::service::chat_push::start(&factory);
    // the chat expiry worker (plans/archive/Comms-Messaging.md §18.3 phase 16): disappearing messages at their time
    moqui_core::service::chat_expiry::start(&factory);
    moqui_core::startup::integration(
        &factory,
        "Cluster notify",
        if notify_listener.is_some() {
            moqui_core::startup::State::on("Postgres LISTEN")
        } else {
            moqui_core::startup::State::off("cluster-member@transport is not notify")
        },
    );
    // the cluster port, as cluster-member@listen says: under auto open now only when the cluster's start found another
    // live member; a failed bind is a Failed row and the boot goes on (plans/archive/Runtime-Config.md §3.5, §6)
    if let Err(err) = registry.run(
        listeners::Scope::Stage(listeners::Stage::ClusterPort),
        moqui_core::listeners::Cause::Boot,
    ) {
        tracing::error!("The cluster port did not start, the server starts without it: {err}");
    }
    notws::install_push().map_err(moqui_lib::error::Error::from)?;
    // whether the kernel's clock is synchronized: a mesh radio's clock is not set from an unsure one (Chat-Mesh §4.2)
    clock_sync::install();
    #[cfg(feature = "ssh")]
    ssh::install_client(&factory, &runtime_dir);
    #[cfg(feature = "sso")]
    sso::install();
    #[cfg(all(feature = "axum", feature = "llm", feature = "tui"))]
    llm::screens::install(&factory);
    // the Assist presenter's browser tool and its workers (calls/presenter@enabled)
    #[cfg(feature = "presenter")]
    presenter::install(&factory);
    // the media helpers (media@enabled), so System › Monitor › Media and the readiness check know whether one answers
    media::install(&factory);
    #[cfg(feature = "print")]
    ipp::install();
    // call media (media-server@enabled), after the cluster so the node registers under its instance id; phone calls
    // (sip-server@enabled), beside the call media they join; XMPP for local users (xmpp-server@enabled, live since
    // RC8); SMTP last, so mail is taken only once everything it runs is up. None of them stops the boot.
    if let Err(err) = registry.run(
        listeners::Scope::Stage(listeners::Stage::Comms),
        moqui_core::listeners::Cause::Boot,
    ) {
        tracing::error!("The comms listeners did not all start, the server starts without them: {err}");
    }
    // the webapp's listeners and after-startup actions, as Java's MoquiContextListener runs them
    moqui_core::web::servlet::started(&factory);
    // the /rest/sm remotes that take a message of any type, one warning each (SEC-RTE-86)
    moqui_core::service::warn_untyped_remotes(&factory);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| moqui_lib::error::Error::new("could not start the http runtime").with_source(err))?;
    tracing::info!(
        "Moqui Framework initialized in {:.3} seconds",
        boot_started.elapsed().as_secs_f64()
    );
    Ok(ServeProcess {
        runtime: Some(runtime),
        pdf: Some(pdf),
        pass_sender: Some(pass_sender),
        listeners: Some(registry),
        cluster_posts,
        notify_listener,
        factory: Some(factory),
        search,
        facade: Some(facade),
        sim: Some(sim),
        db: Some(db),
    })
}

/// How long the axum runtime waits for its blocking tasks when it stops.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
const RUNTIME_SHUTDOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// Drop order is the axum runtime; the XMPP listeners, the SIP engine and call media (before the factory shuts down:
/// call media's last act deregisters the node, and SIP's legs are in it); the factory's shutdown; the PASS sender and
/// the PDF browser; the SMTP listener, the SSH server and the cluster listener (while the request pool is still up);
/// the notification listener; the factory, the search store, the facade, the sim overlay, then the entity database
/// (its driver, then its cluster). The listeners stop through their registry, in those turns.
/// The search store outlives the factory so a dedicated postmaster stops after the facade's clients, and the overlay
/// outlives the facade for its sim pool. It is dropped on the thread that booted it, never a Tokio worker: some
/// listeners' drops block or drop their own runtimes.
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
struct ServeProcess {
    /// Stopped with [`RUNTIME_SHUTDOWN`] as its limit.
    runtime: Option<tokio::runtime::Runtime>,
    pdf: Option<PdfSlot>,
    /// The PASS authority sender, cleared after the factory stops.
    pass_sender: Option<PassSenderSlot>,
    /// SSH, the cluster port, call media, SIP, XMPP, SMTP and the web listeners; none for a boot that opens no
    /// listener.
    listeners: Option<listeners::Registry>,
    /// The topics cluster peers posted, over the cluster port or SSH (`Server::cluster_posts`).
    cluster_posts: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    notify_listener: Option<crate::cluster_notify::NotifyListener>,
    factory: Option<std::sync::Arc<moqui_core::context::ExecutionContextFactory>>,
    search: Option<crate::search::SearchStore>,
    facade: Option<moqui_core::entity::EntityFacade>,
    sim: Option<std::sync::Arc<crate::db::sim::SimOverlay>>,
    db: Option<crate::db::entity_db::EntityDb>,
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
impl Drop for ServeProcess {
    fn drop(&mut self) {
        use listeners::StopPhase;
        // each phase's whole wait: the connections' shutdown-timeout and a margin (the listeners of today stop in their
        // own drops, with their own limits)
        let wait = self
            .factory
            .as_deref()
            .map_or(std::time::Duration::from_secs(35), http::conf_stop_wait);
        if let Some(listeners) = &self.listeners {
            // no pass starts anything after this; `http::listen` has stopped the web listeners already, unless it
            // failed before its stop
            listeners.join_worker();
            listeners.stop(StopPhase::Web, wait);
        }
        if let Some(runtime) = self.runtime.take() {
            // The listener has already waited out its shutdown deadline; a blocking task still running is left.
            runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
        }
        if let Some(listeners) = &self.listeners {
            listeners.stop(StopPhase::BeforeFactory, wait);
        }
        if let Some(factory) = &self.factory {
            factory.shutdown();
        }
        // the media helpers: their input closed, each killed after its grace
        media::stop();
        self.pass_sender.take();
        self.pdf.take();
        if let Some(listeners) = self.listeners.take() {
            listeners.stop(StopPhase::AfterFactory, wait);
            listeners.close();
        }
        self.notify_listener.take();
        self.factory.take();
        self.search.take();
        self.facade.take();
        self.sim.take();
        self.db.take();
        // The last line of a shutdown, after the listeners, telemetry and database have stopped: on stderr, as the
        // telemetry exporter that carries the log has shut down already.
        eprintln!("Moqui server shutdown complete");
    }
}

#[cfg(all(feature = "axum", feature = "edge", any(feature = "postgres", feature = "mysql")))]
type PassSenderSlot = pass_authority::SenderGuard;
#[cfg(all(
    feature = "axum",
    not(feature = "edge"),
    any(feature = "postgres", feature = "mysql")
))]
type PassSenderSlot = NoPassSender;

/// No PASS authority sender in this build.
#[cfg(all(
    feature = "axum",
    not(feature = "edge"),
    any(feature = "postgres", feature = "mysql")
))]
struct NoPassSender;

/// The sender of scripts' calls to a PASS authority over gRPC; with no `edge` feature none, so a call says "gRPC not
/// built into this host".
#[cfg(all(feature = "axum", feature = "edge", any(feature = "postgres", feature = "mysql")))]
fn install_pass_sender() -> PassSenderSlot {
    pass_authority::install_sender()
}

#[cfg(all(
    feature = "axum",
    not(feature = "edge"),
    any(feature = "postgres", feature = "mysql")
))]
fn install_pass_sender() -> PassSenderSlot {
    NoPassSender
}

#[cfg(feature = "pdf")]
type PdfSlot = pdf::PdfGuard;
#[cfg(not(feature = "pdf"))]
type PdfSlot = ();

/// The Chromium engine, or the reason PDF is not available. The server starts either way.
#[cfg(feature = "pdf")]
fn install_pdf(factory: &moqui_core::context::ExecutionContextFactory) -> PdfSlot {
    pdf::install(factory)
}

#[cfg(not(feature = "pdf"))]
fn install_pdf(_factory: &moqui_core::context::ExecutionContextFactory) -> PdfSlot {
    moqui_core::screen::install_pdf_unavailable("PDF is not available: this build leaves out the pdf feature");
}

/// The package this host was built as (docs/Build-Test.md): the largest of `maximal`, `enterprise` and `lite` its
/// features include, else `custom`; `debug` for an unoptimized `maximal` with the dev tools, and `dev` for `lite` with
/// them.
#[must_use]
pub fn build_package() -> &'static str {
    if cfg!(feature = "maximal") {
        if cfg!(all(feature = "devtools", debug_assertions)) {
            "debug"
        } else {
            "maximal"
        }
    } else if cfg!(feature = "enterprise") {
        "enterprise"
    } else if cfg!(feature = "lite") {
        if cfg!(feature = "devtools") {
            "dev"
        } else {
            "lite"
        }
    } else {
        "custom"
    }
}

/// The host's own features in this build; [`moqui_core::build_info::features`] adds the framework's.
#[must_use]
pub fn build_features() -> Vec<&'static str> {
    [
        ("axum", cfg!(feature = "axum")),
        ("embedded-postgres", cfg!(feature = "embedded-postgres")),
        ("postgres", cfg!(feature = "postgres")),
        ("mysql", cfg!(feature = "mysql")),
        ("pdf", cfg!(feature = "pdf")),
        ("ssh", cfg!(feature = "ssh")),
        ("sso", cfg!(feature = "sso")),
        ("print", cfg!(feature = "print")),
        ("inbound-smtp", cfg!(feature = "inbound-smtp")),
        ("tui", cfg!(feature = "tui")),
        ("test-client", cfg!(feature = "test-client")),
        ("devtools", cfg!(feature = "devtools")),
        ("rtc", cfg!(feature = "rtc")),
        ("ml", cfg!(feature = "ml")),
        ("presenter", cfg!(feature = "presenter")),
        ("media", cfg!(feature = "media")),
        ("sip", cfg!(feature = "sip")),
        ("xmpp", cfg!(feature = "xmpp")),
        ("edge", cfg!(feature = "edge")),
        // what moqui-embedded-data was built with (crates/moqui's embed-* features)
        (
            "embed-production",
            moqui_embedded::level() == moqui_embedded::Level::Production,
        ),
        ("embed-all", moqui_embedded::level() == moqui_embedded::Level::All),
        ("embed-opensearch", moqui_embedded::programs::opensearch().is_some()),
        ("embed-chromium", moqui_embedded::programs::chromium().is_some()),
    ]
    .into_iter()
    .filter_map(|(name, built)| built.then_some(name))
    .collect()
}

/// Tell the framework this build's package and host features, once.
fn register_build() {
    sip::install_crypto();
    moqui_core::build_info::set_host(build_package(), &build_features());
}

/// `moqui version`: the version, the package, and every feature.
fn version_text() -> String {
    format!(
        "moqui {} ({}): {}",
        env!("CARGO_PKG_VERSION"),
        build_package(),
        moqui_core::build_info::features().join(", ")
    )
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
struct Ready {
    tx: Option<std::sync::mpsc::Sender<Result<http::ListenReport, String>>>,
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
impl Ready {
    fn fail(&mut self, err: &moqui_lib::error::Error) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Err(err.to_string()));
        }
    }

    fn handoff(
        &mut self,
    ) -> Result<std::sync::mpsc::Sender<Result<http::ListenReport, String>>, moqui_lib::error::Error> {
        self.tx
            .take()
            .ok_or_else(|| moqui_lib::error::Error::new("http server ready sender is gone"))
    }
}

#[cfg(all(feature = "axum", any(feature = "postgres", feature = "mysql")))]
impl Drop for Ready {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Err("http server stopped before it bound a port".to_string()));
        }
    }
}

fn startup_load_flags(conf_text: &str) -> Result<LoadFlags, moqui_lib::error::Error> {
    let conf = moqui_lib::node::MNode::parse_shared("moqui-conf", conf_text)?;
    let types = conf
        .first_named("tools")
        .and_then(|tools| tools.attribute("empty-db-load"))
        .unwrap_or_default();
    Ok(LoadFlags {
        data_types: Some(split_csv(&types)),
        ..LoadFlags::default()
    })
}

fn should_load_data(existing: i64, flags: &LoadFlags, startup: bool) -> bool {
    if startup {
        existing == 0
            && flags
                .data_types
                .as_ref()
                .is_some_and(|types| !types.is_empty() && types.as_slice() != ["none"])
    } else {
        existing == 0 || flags.data_types.is_some() || !flags.components.is_empty()
    }
}

/// A table every data load writes: with it missing the entity files or the database were not the ones meant.
#[cfg(any(feature = "postgres", feature = "mysql"))]
const FIRST_TABLE: &str = "moqui.basic.Enumeration";

#[cfg(any(feature = "postgres", feature = "mysql"))]
fn load_in_context(
    framework_dir: &std::path::Path,
    facade: &moqui_core::entity::EntityFacade,
    flags: &LoadFlags,
    component_data: &[String],
    startup: bool,
    startup_add_missing: bool,
) -> Result<LoadReport, moqui_lib::error::Error> {
    use moqui_core::entity::load_feed::{conf_data_locations, location_in_components};

    let checks_before = moqui_core::service::security_checks_run();
    apply_facade_flags(facade, flags);
    let services_started = std::time::Instant::now();
    register_services(framework_dir, &flags.service_files)?;
    tracing::info!(
        "Service definitions registered in {:.3} seconds",
        services_started.elapsed().as_secs_f64()
    );
    // The ECA rules load on first use; reading the count here puts them in the log at a known point.
    tracing::info!(
        "{} Service ECA rules are active",
        moqui_core::service::info::seca_rules_active()
    );
    // As Java, `startup-add-missing` checks every table now; without it a table is made on first use when
    // `runtime-add-missing` is on, or is left to the database.
    let tables_before_load = if startup_add_missing {
        let mut dirs = facade.entity_dirs();
        dirs.extend(facade.entity_files().iter().cloned());
        let entities = entity_names(framework_dir, &dirs, &factory_served_groups())?;
        if !entities.iter().any(|name| name == FIRST_TABLE) {
            return Err(moqui_lib::error::Error::new(format!(
                "framework entity list has no {FIRST_TABLE}"
            )));
        }
        let refs: Vec<&str> = entities.iter().map(String::as_str).collect();
        tracing::info!("Checking tables for {} framework entities", refs.len());
        facade.check_tables(&refs)?;
        if !facade.table_exists(FIRST_TABLE)? {
            return Err(moqui_lib::error::Error::new(format!(
                "{FIRST_TABLE} was not created before the seed load"
            )));
        }
        true
    } else {
        tracing::info!("Not checking tables at startup, startup-add-missing is not set for group transactional");
        false
    };
    let mut options = load_options(flags);
    let mut records = 0_u64;
    let mut failed_files = Vec::new();
    let load_started = std::time::Instant::now();
    let types = flags
        .data_types
        .as_ref()
        .map_or_else(|| "seed,seed-initial,install".to_string(), |types| types.join(","));
    let existing = entity_count(facade, "moqui.basic.Enumeration")?;
    if let Some(location) = &flags.location {
        ask_for_demo_data(facade, &[location], &mut options, startup)?;
        tracing::info!("Loading entity data from location {location}, data types: {types}");
        records = records.saturating_add(load_one(facade, location, &options, &mut failed_files)?);
    } else if should_load_data(existing, flags, startup) {
        let empty_db_load = startup && existing == 0;
        if existing == 0 {
            tracing::info!("Found 0 Enumeration records, loading empty-db-load data types ({types})");
        } else {
            tracing::info!("Found {existing} Enumeration records, loading requested data types ({types})");
        }
        let framework_files: Vec<String> = framework_xml_paths(framework_dir)?
            .into_iter()
            .filter(|path| {
                !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .ends_with(".eecas.xml")
            })
            .map(|path| path.display().to_string())
            .collect();
        // The conf locations are narrowed to the components; the loader does not filter a location it is given.
        let mut conf_files = conf_data_locations(facade)?;
        conf_files.retain(|location| location_in_components(location, &flags.components));
        let locations: Vec<&String> = framework_files
            .iter()
            .chain(&conf_files)
            .chain(component_data)
            .collect();
        ask_for_demo_data(facade, &locations, &mut options, startup)?;
        let mut listing = String::from("Loading entity data from the following locations:");
        for location in &locations {
            listing.push_str("\n - ");
            listing.push_str(location);
        }
        tracing::info!("{listing}");
        tracing::info!("Loading data types: {types}");
        // Java's checkEmptyDb loads in an AT_OTHER loadDataEmptyDb frame that needs no authorization, marked
        // authorized for all actions, with the anonymous user logged in.
        let frame = empty_db_load.then(EmptyDbLoadFrame::push).transpose()?;
        // The empty-db load fires no real-time data feeds: the records go in without a document indexed or a feed
        // service run for each, and the restarted factory indexes each indexOnStartEmpty feed it finds without an
        // index (index_feeds_on_start_empty).
        let feed_before = facade.flags().disable_data_feed;
        if empty_db_load {
            facade.set_disable_data_feed(true);
        }
        // As Java's `loadAllData`, a location that fails is logged and the load goes on with the next one.
        for location in locations {
            match load_one(facade, location, &options, &mut failed_files) {
                Ok(loaded) => records = records.saturating_add(loaded),
                Err(err) => {
                    let reason = moqui_core::entity::load_feed::error_chain(&err);
                    tracing::error!("Skipping to next file after error loading {location}: {reason}");
                    report_message_errors(location);
                    failed_files.push(moqui_core::entity::load_feed::LoadFailure {
                        location: location.clone(),
                        reason,
                        records: 0,
                    });
                }
            }
        }
        facade.set_disable_data_feed(feed_before);
        drop(frame);
    } else {
        tracing::info!(
            "Found {existing} Enumeration records, NOT loading empty-db-load data types ({types}); use the load command with types or components to load more"
        );
    }
    tracing::info!(
        "Data load of {records} records finished in {:.3} seconds",
        load_started.elapsed().as_secs_f64()
    );
    if !failed_files.is_empty() {
        tracing::error!(
            "{} data files failed to load and were skipped, see the errors above",
            failed_files.len()
        );
    }
    // Report counts Java does not make, counted in Rust-only bins.
    let report = moqui_core::entity::RustOnlyEntityHits::enter(moqui_core::entity::RustOnlyEntityHits::LOAD_REPORT);
    let enumeration = entity_count(facade, "moqui.basic.Enumeration")?;
    let user_group_permission = entity_count(facade, "moqui.security.UserGroupPermission")?;
    drop(report);
    tracing::info!(
        "Loaded {records} records; enumeration {enumeration}; user group permission {user_group_permission}"
    );
    Ok(LoadReport {
        records,
        failed_files,
        empty_db_loaded: startup
            && existing == 0
            && flags.location.is_none()
            && should_load_data(existing, flags, startup),
        enumeration,
        user_group_permission,
        tables_before_load,
        security_checks: moqui_core::service::security_checks_run().saturating_sub(checks_before),
    })
}

/// [`moqui_core::search::index_feeds_on_start_empty`] in a context of its own.
fn index_feeds_on_start_empty(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>) {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::search::index_feeds_on_start_empty();
}

/// The `loadDataEmptyDb` frame of Java's `checkEmptyDb`: authorized for all actions, with the anonymous user logged in
/// when nobody is. On drop the frame pops, then the anonymous login it started ends, as Java's `finally`.
#[cfg(any(feature = "postgres", feature = "mysql"))]
struct EmptyDbLoadFrame {
    anonymous: moqui_core::context::AnonymousLogin,
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
impl EmptyDbLoadFrame {
    fn push() -> Result<Self, moqui_lib::error::Error> {
        let pushed = moqui_core::context::ExecutionContext::with_current(|ctx| {
            ctx.push_checked(
                "AT_OTHER",
                "loadDataEmptyDb",
                "all",
                moqui_core::context::Authz::NotRequired,
                moqui_core::context::Tarpit::Count,
                None,
            )?;
            let mut frame = Self {
                anonymous: moqui_core::context::AnonymousLogin::default(),
            };
            ctx.grant_anonymous(moqui_core::context::AnonymousAccess::All, None);
            if let Err(err) = frame.anonymous.begin() {
                let _ = ctx.pop();
                return Err(err);
            }
            Ok::<Self, moqui_core::context::Error>(frame)
        });
        match pushed {
            Some(Ok(frame)) => Ok(frame),
            Some(Err(err)) => Err(moqui_lib::error::Error::new(err.to_string())),
            None => Err(moqui_lib::error::Error::new(
                "the empty-db load has no execution context",
            )),
        }
    }
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
impl Drop for EmptyDbLoadFrame {
    fn drop(&mut self) {
        moqui_core::context::ExecutionContext::with_current(|ctx| {
            let _ = ctx.pop();
        });
        self.anonymous.end();
    }
}

/// As `EntityDataLoaderImpl` after each file: errors left in the message facade (an ECA action's failed service call,
/// for one) are logged and cleared, so they are seen and do not stop the rules of the next file.
fn report_message_errors(location: &str) {
    moqui_core::context::ExecutionContext::with_current(|ctx| {
        let mut message = ctx.message();
        if !message.errors().is_empty() {
            tracing::error!(
                "Error messages loading entity data from {location}: {}",
                message.errors().join("; ")
            );
            message.clear_errors();
        }
    });
}

/// One data location: logs the start and "Loaded N records ... in N.NNs" like `EntityDataLoaderImpl`.
#[cfg(any(feature = "postgres", feature = "mysql"))]
fn load_one(
    facade: &moqui_core::entity::EntityFacade,
    location: &str,
    options: &moqui_core::entity::load_feed::LoadOptions,
    failed_files: &mut Vec<moqui_core::entity::load_feed::LoadFailure>,
) -> Result<u64, moqui_lib::error::Error> {
    let started = std::time::Instant::now();
    tracing::info!("Loading entity data from {location}");
    let loaded = moqui_core::entity::load_feed::load_entity_data(facade, location, options)?;
    let records = loaded.records;
    failed_files.extend(loaded.failures);
    report_message_errors(location);
    tracing::info!(
        "Loaded {records} records from {location} in {:.2}s",
        started.elapsed().as_secs_f64()
    );
    Ok(records)
}

/// True when `left` and `right` name the same directory, directly or once canonicalized.
pub(crate) fn same_dir(left: &std::path::Path, right: &std::path::Path) -> bool {
    left == right || matches!((std::fs::canonicalize(left), std::fs::canonicalize(right)), (Ok(a), Ok(b)) if a == b)
}

/// For each component, its data files in load order (`moqui_core::entity::load_feed::component_data_locations`): its
/// entity files when seed data loads, then its `data` directory. The framework is not here: its files come from the
/// conf. Only the components in `flags.components` when it names some.
fn component_data_locations(factory: &moqui_core::context::ExecutionContextFactory, flags: &LoadFlags) -> Vec<String> {
    let seed = flags
        .data_types
        .as_ref()
        .is_none_or(|types| types.is_empty() || types.iter().any(|kind| kind == "seed" || kind == "all"));
    let mut locations = Vec::new();
    for info in factory.components().iter() {
        if same_dir(&info.location, factory.framework_dir())
            || (!flags.components.is_empty() && !flags.components.contains(&info.name))
        {
            continue;
        }
        locations.extend(moqui_core::entity::load_feed::component_data_locations(
            &info.name,
            &info.location,
            seed,
        ));
    }
    locations
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
fn apply_facade_flags(facade: &moqui_core::entity::EntityFacade, flags: &LoadFlags) {
    if flags.raw || flags.disable_entity_eca {
        facade.set_disable_entity_eca(true);
    }
    if flags.raw || flags.disable_audit_log {
        facade.set_disable_audit_log(true);
    }
    if flags.raw || flags.disable_fk_create {
        facade.set_disable_fk_create(true);
    }
    if flags.raw || flags.disable_data_feed {
        facade.set_disable_data_feed(true);
    }
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
fn register_services(
    framework_dir: &std::path::Path,
    extra: &[std::path::PathBuf],
) -> Result<(), moqui_lib::error::Error> {
    let lint_error = |err: moqui_core::context::Error| moqui_lib::error::Error::new(err.to_string());
    // Explicitly supplied service files must register. A failure there stops the load.
    if !extra.is_empty() {
        let own = moqui_core::service::check(extra).map_err(lint_error)?;
        if !own.is_empty() {
            return Err(moqui_lib::error::Error::new(format!(
                "service definitions failed to register:\n{}",
                own.join("\n")
            )));
        }
    }
    let mut paths = configured_service_paths(framework_dir)?;
    paths.extend(extra.iter().cloned());
    // A service that does not register is left out with its reason; the others still register.
    let skipped = moqui_core::service::lint(&paths).map_err(lint_error)?;
    for reason in &skipped {
        tracing::warn!("Service not registered: {reason}");
    }
    if !skipped.is_empty() {
        tracing::warn!(
            "{} service definition problem(s), those services are not registered; run `moqui lint` for details",
            skipped.len()
        );
    }
    for name in moqui_core::service::undefined_recent_auth_jobs() {
        tracing::error!(
            "The conf's recent-auth-job {name} is no service: who starts a job of the one that was meant is not asked for a recent sign-in"
        );
    }
    Ok(())
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
fn entity_count(facade: &moqui_core::entity::EntityFacade, name: &str) -> Result<i64, moqui_lib::error::Error> {
    facade.find(name)?.count()
}

fn framework_xml_paths(framework_dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, moqui_lib::error::Error> {
    use moqui_lib::node::MNode;

    let conf = MNode::parse_file(framework_dir.join("conf/MoquiDefaultConf.xml"))?;
    let facade = conf
        .first_named("entity-facade")
        .ok_or_else(|| moqui_lib::error::Error::new("conf has no entity-facade"))?;
    let mut paths = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for node in facade.named_iter("load-entity") {
        let Some(location) = node.attribute("location") else {
            continue;
        };
        let path = resolve_framework_location(framework_dir, &location)?;
        if moqui_lib::vfs::is_file(&path) {
            push_unique(&mut paths, &mut seen, path);
        }
    }
    for path in moqui_core::entity::entity_definition_paths(&framework_dir.join("entity"))? {
        push_unique(&mut paths, &mut seen, path);
    }
    Ok(paths)
}

fn push_unique(
    paths: &mut Vec<std::path::PathBuf>,
    seen: &mut std::collections::BTreeSet<std::path::PathBuf>,
    path: std::path::PathBuf,
) {
    let key = std::fs::canonicalize(&path).unwrap_or_else(|_| moqui_lib::vfs::normalize(&path));
    if seen.insert(key) {
        paths.push(path);
    }
}

/// The groups of the conf's datasources with an `object-factory` (`logging`): a store that is not this database, or
/// none served here.
fn factory_served_groups() -> Vec<String> {
    use moqui_core::entity::datasource::{datasource_attribute, datasource_nodes};
    moqui_core::context::ExecutionContext::with_current(|ec| {
        moqui_lib::node::MNode::parse_shared("moqui-conf", &ec.factory().conf_text())
            .map(|conf| {
                datasource_nodes(&conf)
                    .iter()
                    .filter(|node| !datasource_attribute(node, "object-factory").is_empty())
                    .map(|node| datasource_attribute(node, "group-name"))
                    .collect()
            })
            .unwrap_or_default()
    })
    .unwrap_or_default()
}

/// The entities of the framework conf's files, then of each path in `entity_dirs` after the framework's own (the first):
/// the components' `entity` directories and the conf's other `load-entity` files. Left out are those of the groups `skipped`, whose datasources are not SQL databases
/// ([`factory_served_groups`]). The other groups have datasources of their own (`content`) or share the transactional
/// one.
fn entity_names(
    framework_dir: &std::path::Path,
    entity_dirs: &[std::path::PathBuf],
    skipped: &[String],
) -> Result<Vec<String>, moqui_lib::error::Error> {
    use moqui_lib::node::MNode;

    let mut names = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut paths = framework_xml_paths(framework_dir)?;
    for path in entity_dirs.iter().skip(1) {
        if moqui_lib::vfs::is_file(path) {
            paths.push(path.clone());
        } else {
            paths.extend(moqui_core::entity::entity_definition_paths(path)?);
        }
    }
    for path in paths {
        match MNode::parse_file(&path) {
            Ok(root) => collect_entities(&root, skipped, &mut names, &mut seen),
            Err(err) => {
                tracing::error!(file = %path.display(), error = %err, "Could not read entities for the table check")
            }
        }
    }
    Ok(names)
}

fn collect_entities(
    node: &moqui_lib::node::MNode,
    skipped: &[String],
    names: &mut Vec<String>,
    seen: &mut std::collections::BTreeSet<String>,
) {
    if node.has_name("entity") {
        if !node.attribute("group").is_some_and(|group| skipped.contains(&group)) {
            if let Some(full) = full_entity_name(node) {
                if seen.insert(full.clone()) {
                    names.push(full);
                }
            }
        }
        return;
    }
    if node.has_name("seed-data") {
        return;
    }
    for child in node.child_iter() {
        collect_entities(&child, skipped, names, seen);
    }
}

fn full_entity_name(node: &moqui_lib::node::MNode) -> Option<String> {
    let name = node.attribute("entity-name")?;
    if name.is_empty() {
        return None;
    }
    match node.attribute("package") {
        Some(package) if !package.is_empty() => Some(format!("{package}.{name}")),
        _ => Some(name),
    }
}

fn configured_service_paths(
    framework_dir: &std::path::Path,
) -> Result<Vec<std::path::PathBuf>, moqui_lib::error::Error> {
    use moqui_lib::node::MNode;

    let conf = MNode::parse_file(framework_dir.join("conf/MoquiDefaultConf.xml"))?;
    let facade = conf
        .first_named("service-facade")
        .ok_or_else(|| moqui_lib::error::Error::new("conf has no service-facade"))?;
    let mut paths = Vec::new();
    for node in facade.named_iter("service-file") {
        let Some(location) = node.attribute("location") else {
            continue;
        };
        if location.is_empty() {
            continue;
        }
        match resolve_framework_location(framework_dir, &location) {
            Ok(path) => paths.push(path),
            Err(err) => {
                tracing::error!(error = %err, "Could not resolve service-file location {location}, skipping it")
            }
        }
    }
    Ok(paths)
}

/// The framework component beside `tools` and `webroot`, unless `MOQUI_FRAMEWORK` names another directory; an
/// installed runtime (`--installed`) always uses its own.
fn framework_from_env(runtime: &std::path::Path) -> std::path::PathBuf {
    std::env::var_os("MOQUI_FRAMEWORK")
        .filter(|_| moqui_lib::env::get_property("MOQUI_INSTALLED_RUNTIME").is_none())
        .map_or_else(|| moqui_core::context::default_framework_dir(runtime), Into::into)
}

fn resolve_framework_location(
    framework_dir: &std::path::Path,
    location: &str,
) -> Result<std::path::PathBuf, moqui_lib::error::Error> {
    if let Some(rest) = location
        .strip_prefix("classpath://")
        .or_else(|| location.strip_prefix("classpath:"))
    {
        return Ok(framework_dir.join(rest.trim_start_matches('/')));
    }
    if let Some(rest) = framework_component_path(location) {
        return Ok(framework_dir.join(rest));
    }
    if let Some(rest) = location.strip_prefix("file:") {
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        return Ok(std::path::PathBuf::from(rest));
    }
    if location.starts_with("component://") || location.starts_with("component:") {
        return Err(moqui_lib::error::Error::new(format!(
            "component location is not resolved by the host loader: {location}"
        )));
    }
    Ok(std::path::PathBuf::from(location))
}

/// `component://framework/service|entity|data|screen|template/...`, the paths that used to be `classpath://`.
fn framework_component_path(location: &str) -> Option<&str> {
    let rest = location
        .strip_prefix("component://")
        .or_else(|| location.strip_prefix("component:"))?
        .trim_start_matches('/');
    let (name, path) = rest.split_once('/')?;
    if name != "framework" {
        return None;
    }
    let path = path.trim_start_matches('/');
    let directory = path.split('/').next().unwrap_or("");
    if matches!(directory, "service" | "entity" | "data" | "screen" | "template") {
        Some(path)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
