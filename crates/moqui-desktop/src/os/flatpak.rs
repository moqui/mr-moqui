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

//! The app as a Flatpak (docs/Build-Test.md, "The Flatpak"): what it may do on the computer around its sandbox, and how
//! it starts again.
//!
//! **Developer tools and the computer.** The package has no home folder and starts no program outside its sandbox. The
//! Dev AIDE and the browser terminal are of little use so, and a page or a flaw in the app would have both, were they the
//! package's. Flatpak holds an app to the permissions it started with, and no app can give itself more. So the person
//! gives them, with one command in a terminal ([`grant_command`]), when Developer tools go on; when they go off the app,
//! which may start programs until then, takes them back itself ([`revoke`]) and starts again without them. A start with
//! Developer tools off that has them does the same ([`dropped_host_access`]).
//!
//! **A restart** is a new start of the package by Flatpak's portal: the sandbox ends with the app's first process, and a
//! start is what takes changed permissions and an updated package.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use moqui_lib::flatpak;
use tauri::AppHandle;

/// What Developer tools need outside the sandbox: the home folder and `/tmp`, where a developer's work is, the sockets of
/// Podman and Docker for the agents' containers, and programs started there (the terminal's shell, git, cargo).
const FILES: [&str; 4] = ["home", "/tmp", "xdg-run/podman", "/run/docker.sock"];

/// The variable that says this start was made without the access an earlier one had, so it is not tried again.
const DROPPED_ENV: &str = "MOQUI_DESKTOP_HOST_ACCESS_DROPPED";

/// The package's command, which starts the app with Chromium's sandbox (linux/flatpak/moqui-desktop.sh).
const COMMAND: &str = "/app/bin/moqui-desktop";

/// The app is to start again once it has quit.
static RESTART: AtomicBool = AtomicBool::new(false);

/// Whether the app runs as a Flatpak.
pub(crate) fn here() -> bool {
    flatpak::info().is_some()
}

/// The arguments of `flatpak` that allow (`allow`), or take back, what Developer tools need, for the app `id`.
pub(crate) fn override_args(id: &str, allow: bool) -> Vec<String> {
    let (files, talk) = if allow {
        ("--filesystem=", "--talk-name=")
    } else {
        ("--nofilesystem=", "--no-talk-name=")
    };
    let mut args = vec!["override".to_string(), "--user".to_string()];
    args.extend(FILES.iter().map(|path| format!("{files}{path}")));
    args.push(format!("{talk}{}", flatpak::HOST_NAME));
    args.push(id.to_string());
    args
}

/// The command a person runs in a terminal to allow it.
pub(crate) fn grant_command() -> String {
    format!("flatpak {}", override_args(super::IDENTIFIER, true).join(" "))
}

/// Take back what Developer tools were allowed, from the next start on. Nothing outside a Flatpak, or without it.
pub(crate) fn revoke() {
    if !flatpak::host_commands() {
        return;
    }
    match flatpak::host_command("flatpak")
        .args(override_args(super::IDENTIFIER, false))
        .status()
    {
        Ok(status) if status.success() => {
            tracing::info!("The app's access to the home folder and to programs outside its sandbox is taken back");
        }
        Ok(status) => {
            tracing::error!("The app's access outside its sandbox was not taken back: flatpak ended with {status}")
        }
        Err(err) => tracing::error!("The app's access outside its sandbox was not taken back: {err}"),
    }
}

/// Before the app starts: whether this start is to end, as it had access outside the sandbox with Developer tools off and
/// one without it was made in its place. A start that still has it after that goes on: the access is the package's here (a
/// system-wide override), which this user's own does not take away.
pub(crate) fn dropped_host_access(config_dir: &Path) -> bool {
    if !flatpak::host_commands() || crate::node::dev_tools_on(config_dir) {
        return false;
    }
    if std::env::var_os(DROPPED_ENV).is_some() {
        eprintln!(
            "moqui-desktop: Developer tools are off, and the app may still start programs outside its sandbox: see \
             flatpak override --show {} and the same with --system",
            super::IDENTIFIER
        );
        return false;
    }
    revoke();
    match spawn(&[(DROPPED_ENV, "1")]) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("moqui-desktop: the app did not start again without its access outside the sandbox: {err}");
            false
        }
    }
}

/// Quit and start again, by the portal in a Flatpak ([`start_again`]) and by Tauri elsewhere.
pub(crate) fn request_restart(app: &AppHandle) {
    if here() {
        RESTART.store(true, Ordering::SeqCst);
        app.exit(0);
    } else {
        app.request_restart();
    }
}

/// At the app's end, once its node has stopped: the start [`request_restart`] asked for.
pub(crate) fn start_again() {
    if RESTART.swap(false, Ordering::SeqCst) {
        if let Err(err) = spawn(&[]) {
            tracing::error!("The app did not start again: {err}");
        }
    }
}

/// Start the package again beside this run, with this run's arguments and `env`.
#[cfg(target_os = "linux")]
fn spawn(env: &[(&str, &str)]) -> Result<(), String> {
    use std::collections::HashMap;
    use std::os::fd::AsFd;
    use std::os::unix::ffi::OsStringExt;
    use zbus::zvariant::{Fd, Value};

    /// The newest version of the package, when it was updated while the app ran.
    const LATEST_VERSION: u32 = 2;

    // the portal takes paths and arguments as bytes that end in a zero
    let bytes = |text: std::ffi::OsString| {
        let mut bytes = text.into_vec();
        bytes.push(0);
        bytes
    };
    let argv: Vec<Vec<u8>> = std::iter::once(COMMAND.into())
        .chain(std::env::args_os().skip(1))
        .map(bytes)
        .collect();
    let env: HashMap<&str, &str> = env.iter().copied().collect();
    // this run's own: its output stays where it was, and the portal, which passes `env` by a descriptor it numbers after
    // these, would take 0 for that one without them, and its flatpak refuses it
    let (stdin, stdout, stderr) = (std::io::stdin(), std::io::stdout(), std::io::stderr());
    let fds: HashMap<u32, Fd<'_>> = HashMap::from([
        (0, Fd::from(stdin.as_fd())),
        (1, Fd::from(stdout.as_fd())),
        (2, Fd::from(stderr.as_fd())),
    ]);
    let bus = zbus::blocking::Connection::session().map_err(|err| err.to_string())?;
    bus.call_method(
        Some("org.freedesktop.portal.Flatpak"),
        "/org/freedesktop/portal/Flatpak",
        Some("org.freedesktop.portal.Flatpak"),
        "Spawn",
        &(
            bytes("/".into()),
            argv,
            fds,
            env,
            LATEST_VERSION,
            HashMap::<&str, Value<'_>>::new(),
        ),
    )
    .map(|_| ())
    .map_err(|err| err.to_string())
}

#[cfg(not(target_os = "linux"))]
fn spawn(_env: &[(&str, &str)]) -> Result<(), String> {
    Err("a Flatpak runs on Linux".to_string())
}

/// Have the desktop start the app at login, or not: the Background portal, which writes the autostart entry outside the
/// sandbox and may ask the person. Waits for the answer, so never on the event loop.
#[cfg(target_os = "linux")]
pub(crate) fn request_autostart(on: bool) -> Result<bool, String> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    let failed = |err: zbus::Error| err.to_string();
    let bus = Connection::session().map_err(failed)?;
    // the request's path, known before the call from the caller's name and a token, so its answer is not missed
    let token = format!("moqui_autostart_{}", std::process::id());
    let sender = bus.unique_name().ok_or("no name on the session bus")?;
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let request = Proxy::new(&bus, PORTAL, path, "org.freedesktop.portal.Request").map_err(failed)?;
    let mut answers = request.receive_signal("Response").map_err(failed)?;
    let options: HashMap<&str, Value<'_>> = HashMap::from([
        ("handle_token", Value::from(token.as_str())),
        ("reason", Value::from("Start MR Moqui when you sign in")),
        ("autostart", Value::from(on)),
        ("commandline", Value::from(vec!["moqui-desktop"])),
    ]);
    let portal = Proxy::new(
        &bus,
        PORTAL,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Background",
    )
    .map_err(failed)?;
    let _: OwnedObjectPath = portal.call("RequestBackground", &("", options)).map_err(failed)?;
    let answer = answers.next().ok_or("the desktop did not answer")?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize().map_err(failed)?;
    if code != 0 {
        return Err(format!("the desktop refused it (answer {code})"));
    }
    Ok(results
        .get("autostart")
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(on))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn request_autostart(_on: bool) -> Result<bool, String> {
    Err("a Flatpak runs on Linux".to_string())
}

#[cfg(test)]
#[path = "flatpak_tests.rs"]
mod tests;
