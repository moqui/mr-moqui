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

//! A Chromium process driven over DevTools, for the PDF engine ([`crate::pdf`]) and the presenter's browser worker
//! (plans/archive/Assist-Presenter.md §2.2): started with only a named environment, in a process group of its own, with
//! DevTools on its pipe on Unix (a loopback port elsewhere), and its profile directory removed when it stops.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use moqui_lib::error::Error;

use super::cdp::Connection;
#[cfg(not(unix))]
use super::{devtools_url, PORT_ARGS};

/// The variables of the server's environment Chromium gets beside `moqui_lib::env::CHILD_ENV_NAMES`: the user's runtime,
/// config and cache directories, fonts, and a display when there is one.
pub(crate) const CHROMIUM_ENV: &[&str] = &[
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "FONTCONFIG_PATH",
    "FONTCONFIG_FILE",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "DBUS_SESSION_BUS_ADDRESS",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
];

/// How long the browser may take to start listening.
pub(crate) const START_WAIT: Duration = Duration::from_secs(30);

/// How the caller reaches the browser's DevTools.
pub(crate) enum Endpoint {
    /// On Unix, the pipe on the browser's descriptors 3 and 4: no socket another local process could open (SEC-SCR-10).
    #[cfg(unix)]
    Pipe(std::process::ChildStdin, std::process::ChildStdout),
    /// Elsewhere, the loopback port from `DevToolsActivePort`.
    #[cfg(not(unix))]
    Url(String),
}

/// A browser start that failed, with the AppArmor hint where unprivileged user namespaces are limited.
pub(crate) fn start_error(err: Error, binary: &Path) -> Error {
    if super::userns_restricted() {
        Error::new(format!(
            "{err}; AppArmor limits unprivileged user namespaces here, so {} may need an AppArmor profile to start its \
             sandbox (./moq help chromium-download)",
            binary.display()
        ))
    } else {
        err
    }
}

/// The browser process and its profile directory. Drop kills the process group and removes the profile.
pub(crate) struct ChromiumProcess {
    child: Child,
    profile: PathBuf,
}

impl ChromiumProcess {
    /// Start `binary` with `args` (the caller's: [`super::launch_args`] and its own) and the profile directory
    /// `profile`, which the caller made: on Unix with DevTools on its pipe, through `/bin/sh`, which gives it the pipes
    /// as its descriptors 3 and 4 and then becomes it (`exec`), so the process is the browser's; elsewhere with a
    /// loopback port, whose address it waits for. `purpose` names it in errors.
    ///
    /// # Errors
    ///
    /// Returns an error when the process does not start.
    pub(crate) fn spawn(
        binary: &Path,
        profile: PathBuf,
        args: &[String],
        purpose: &str,
    ) -> Result<(Self, Endpoint), Error> {
        #[cfg(unix)]
        let mut command = {
            // $0 is the browser and $@ its arguments; fd 3 reads our commands, fd 4 writes its answers
            let mut command = Command::new("/bin/sh");
            command
                .arg("-c")
                .arg("exec \"$0\" \"$@\" 3<&0 4>&1 </dev/null >/dev/null")
                .arg(binary);
            command
        };
        #[cfg(not(unix))]
        let mut command = Command::new(binary);
        // only the named environment, never the server's secrets (plans/archive/Security-Review-Low.md SEC-OUT-09)
        moqui_lib::env::limit_child_env(&mut command, CHROMIUM_ENV);
        command.args(args);
        #[cfg(unix)]
        command
            .args(super::PIPE_ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        #[cfg(not(unix))]
        command.args(PORT_ARGS).stdin(Stdio::null()).stdout(Stdio::null());
        command
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .env_remove("NOTIFY_SOCKET")
            .stderr(Stdio::null());
        isolate_process_group(&mut command);
        let child = command
            .spawn()
            .map_err(|err| Error::new(format!("could not start {}", binary.display())).with_source(err))?;
        let mut process = Self { child, profile };
        #[cfg(unix)]
        {
            let (Some(commands), Some(answers)) = (process.child.stdin.take(), process.child.stdout.take()) else {
                return Err(Error::new(format!(
                    "the {purpose} browser started with no DevTools pipe"
                )));
            };
            Ok((process, Endpoint::Pipe(commands, answers)))
        }
        #[cfg(not(unix))]
        {
            let _ = purpose;
            let url = devtools_url(&process.profile, &mut process.child, START_WAIT)
                .map_err(|err| start_error(err, binary))?;
            Ok((process, Endpoint::Url(url)))
        }
    }

    /// Whether the browser has not exited.
    pub(crate) fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for ChromiumProcess {
    fn drop(&mut self) {
        // The renderer and GPU processes are in the same group.
        kill_tree(&mut self.child);
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

/// The DevTools connection of a browser [`ChromiumProcess::spawn`] started: over the pipe, up once it answers
/// `Browser.getVersion`; elsewhere over its socket. `purpose` names the pipe's threads.
///
/// # Errors
///
/// Returns an error when the browser does not answer within [`START_WAIT`].
pub(crate) async fn connect(endpoint: Endpoint, binary: &Path, purpose: &str) -> Result<Connection, Error> {
    #[cfg(unix)]
    {
        let Endpoint::Pipe(commands, answers) = endpoint;
        let connection = Connection::over_pipe(commands, answers, purpose)?;
        // a pipe has no address to wait for: the browser is up once it answers
        connection
            .call(None, "Browser.getVersion", serde_json::json!({}), START_WAIT)
            .await
            .map_err(|err| start_error(err, binary))?;
        Ok(connection)
    }
    #[cfg(not(unix))]
    {
        let _ = (binary, purpose);
        let Endpoint::Url(url) = endpoint;
        Connection::connect(&url).await
    }
}

/// Put the browser in its own process group so its renderer and GPU children die with it.
fn isolate_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NEW_PROCESS_GROUP. `taskkill /T` then reaches the renderer and GPU processes.
        command.creation_flags(0x0000_0200);
    }
}

/// Kill the browser and the helpers in its process group.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        // by kill(2): procps-ng 4.0.4's `kill` before Debian's 4.0.4-8 (Ubuntu 24.04's) misreads a negative pid as an
        // option and may signal every process of the user, the server's own among them (procps-ng commit bfbaf43a)
        if let Some(pid) = i32::try_from(child.id()).ok().and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}
