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

//! `moqui-ml-helper serve` (plans/archive/Candle-Vulkan.md §6, RH2): its arguments, and everything read and bound before the
//! sandbox holds (the settings, the keys, the certificate and its key, the listener).
//!
//! ```text
//! moqui-ml-helper serve --listen <address:port> [--config <file>] [--keys <file>] [--tls-cert <pem> --tls-key <pem>]
//!     [--models <dir>] [--model <id>]... [--scripts <dir>] [--device <name>]
//!     [--max-memory-mb <n>] [--max-concurrent <n|auto>] [--allow-unconfined]
//! ```
//!
//! The settings are a standalone helper's ([`crate::standalone::settings`]: a TOML `--config` and the setting flags
//! over it, whose `listen`, `keys`, `tls-cert` and `tls-key` the flags of those names override), or the raw JSON form
//! (`--config <file>.json`, [`config`]).
//!
//! A listener on an address other than loopback needs keys (the helper refuses to start without them), and serves
//! only under its sandbox (Landlock and seccomp both held) unless `--allow-unconfined` says otherwise; without TLS the
//! log says a reverse proxy should terminate it.

use std::net::SocketAddr;
use std::path::PathBuf;

use super::{config, tls, Keys, Limits, Setup};
use crate::standalone::{Flags, Settings};

/// The exit code of arguments or settings the helper cannot serve with.
pub const EXIT_USAGE: i32 = 2;

const USAGE: &str = "usage: moqui-ml-helper serve --listen <address:port> [--config <settings.toml | raw.json>] \
                     [--keys <file>] [--admin-key <file> [--admin-state <dir>] [--copy-from <url>]...] [--tls-cert <pem file> --tls-key <pem file>] [--models <dir>] \
                     [--model <id>]... [--scripts <dir>] [--device <name>] \
                     [--max-memory-mb <n>] [--max-concurrent <n|auto>] [--allow-unconfined]";

/// The serve mode's arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub listen: Option<String>,
    /// `--config` and the standalone settings' flags.
    pub flags: Flags,
    pub keys: Option<PathBuf>,
    pub admin_key: Option<PathBuf>,
    pub admin_state: Option<PathBuf>,
    pub copy_from: Vec<String>,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    /// Serves off loopback even where Landlock or seccomp cannot hold it (an old kernel, macOS, Windows).
    pub allow_unconfined: bool,
}

/// The arguments after `serve`.
///
/// # Errors
///
/// An argument not known, or one without its value.
pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--allow-unconfined" {
            parsed.allow_unconfined = true;
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next().cloned())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        if parsed.flags.take(name, &mut value)? {
            continue;
        }
        match name {
            "--listen" => parsed.listen = Some(value()?),
            "--admin-key" => parsed.admin_key = Some(PathBuf::from(value()?)),
            "--admin-state" => parsed.admin_state = Some(PathBuf::from(value()?)),
            "--copy-from" => parsed.copy_from.push(value()?),
            "--keys" => parsed.keys = Some(PathBuf::from(value()?)),
            "--tls-cert" => parsed.tls_cert = Some(PathBuf::from(value()?)),
            "--tls-key" => parsed.tls_key = Some(PathBuf::from(value()?)),
            other => return Err(format!("{other} is not an argument of serve")),
        }
    }
    Ok(parsed)
}

/// Everything the serve mode runs with, read and bound: the settings, the keys, the TLS and the listener. A listener
/// on an address other than loopback without keys is refused.
///
/// # Errors
///
/// What is missing or does not read, or the listener not bound.
pub fn setup(args: &Args) -> Result<Setup, String> {
    let managed = args.admin_key.is_some();
    let (initial, standalone) = if managed {
        (None, Some(crate::standalone::settings::read(&args.flags)?))
    } else {
        if args.admin_state.is_some() || !args.copy_from.is_empty() {
            return Err("--admin-state and --copy-from require --admin-key".into());
        }
        let loaded = config::load(&args.flags)?;
        (Some(loaded.config), loaded.standalone)
    };
    // the standalone settings' listener, keys and certificate where the flags give none
    let file = standalone.as_ref();
    let listen = args
        .listen
        .clone()
        .or_else(|| file.and_then(|settings| settings.listen.clone()))
        .ok_or("--listen is required (or listen in the settings)")?;
    let address: SocketAddr = listen
        .parse()
        .map_err(|error| format!("--listen {listen} is not an address and port: {error}"))?;
    let or_file = |flag: &Option<PathBuf>, of: fn(&Settings) -> &Option<PathBuf>| {
        flag.clone().or_else(|| file.and_then(|settings| of(settings).clone()))
    };
    let keys = or_file(&args.keys, |settings| &settings.keys);
    let keys = keys.as_deref().map(Keys::read).transpose()?;
    let loopback = address.ip().to_canonical().is_loopback();
    if keys.is_none() && managed {
        return Err("--keys is required with --admin-key because management and inference have separate keys".into());
    }
    if keys.is_none() && !loopback {
        return Err(format!(
            "--listen {address} is not a loopback address: --keys is required, so the engine is not open to anyone \
             who reaches the port"
        ));
    }
    let tls_cert = or_file(&args.tls_cert, |settings| &settings.tls_cert);
    let tls_key = or_file(&args.tls_key, |settings| &settings.tls_key);
    let tls = match (&tls_cert, &tls_key) {
        (Some(cert), Some(key)) => Some(tls::server_config(cert, key)?),
        (None, None) => None,
        _ => return Err("--tls-cert and --tls-key go together".to_string()),
    };
    if !loopback && managed && (args.allow_unconfined || tls.is_none()) {
        return Err("managed serve off loopback requires TLS and confinement".to_string());
    }
    if tls.is_none() && !loopback {
        tracing::warn!(
            "serving plain HTTP on {address}, not loopback: put a reverse proxy that terminates TLS in front of it, \
             or give --tls-cert and --tls-key, or the keys and the prompts cross the network in the clear"
        );
    }
    let listener =
        std::net::TcpListener::bind(address).map_err(|error| format!("--listen {address} was not bound: {error}"))?;
    let (admin, config) = if let Some(config) = initial {
        (None, config)
    } else {
        let (admin, config) = super::admin::Admin::new(
            args,
            standalone.ok_or("missing settings")?,
            keys.as_ref().ok_or("--keys is required")?,
        )?;
        (Some(admin), config)
    };
    Ok(Setup {
        admin,
        config,
        keys,
        tls,
        listener,
        confine: true,
        strict: !loopback && !args.allow_unconfined,
        limits: Limits::default(),
        devices: None,
    })
}

/// `moqui-ml-helper serve <args>`: the exit code.
pub fn main(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return 0;
    }
    let setup = match parse(args).and_then(|args| setup(&args)) {
        Ok(setup) => setup,
        Err(error) => {
            tracing::error!("{error}");
            eprintln!("moqui-ml-helper serve: {error}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    if let Ok(address) = setup.listener.local_addr() {
        tracing::info!(
            "listening on {address} ({})",
            if setup.tls.is_some() { "https" } else { "http" }
        );
    }
    super::run(setup, stopped())
}

/// How long the engine's shutdown may take after a stop signal, before the process ends without it.
#[cfg(unix)]
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// Completes when the process is told to stop. The first process of a container has no default for these signals:
/// unhandled, `docker stop` waits out its whole grace and kills it.
#[cfg(unix)]
async fn stopped() {
    use tokio::signal::unix::{signal, SignalKind};
    let (mut term, mut interrupt) = match (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) {
        (Ok(term), Ok(interrupt)) => (term, interrupt),
        (Err(error), _) | (_, Err(error)) => {
            tracing::warn!("a stop signal ends the helper without shutting its engine down: {error}");
            return std::future::pending().await;
        }
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = interrupt.recv() => {}
    }
    tracing::info!("told to stop");
    std::thread::spawn(|| {
        std::thread::sleep(STOP_WAIT);
        std::process::exit(0);
    });
}

/// Elsewhere the system ends the process.
#[cfg(not(unix))]
async fn stopped() {
    std::future::pending().await
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
