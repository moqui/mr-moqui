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

//! The Flatpak this process runs in, if it does (docs/Build-Test.md, "The Flatpak"), as `/.flatpak-info` says: Flatpak
//! writes that file for each start and the sandbox cannot change it. The desktop app's package may run nothing on the
//! computer around it; the person allows that with Developer tools, as an override of the package's permissions
//! (`crates/moqui-desktop/src/os/flatpak.rs`). Where it is allowed, the browser terminal and the dev tools run their
//! programs there ([`host_command`]).

use std::process::Command;
use std::sync::OnceLock;

/// The name on the session bus that starts programs outside the sandbox.
pub const HOST_NAME: &str = "org.freedesktop.Flatpak";

/// What `/.flatpak-info` says of this start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// The app's id, `org.moqui.desktop`.
    pub app_id: String,
    /// Programs may be started outside the sandbox.
    pub host_commands: bool,
}

/// The text of a `/.flatpak-info`, a key file. None without an application's name: a runtime alone, or another file.
#[must_use]
pub fn parse(text: &str) -> Option<Info> {
    let mut info = Info::default();
    let mut group = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            group = name;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match (group, key.trim(), value.trim()) {
            ("Application", "name", name) => info.app_id = name.to_string(),
            ("Session Bus Policy", HOST_NAME, policy) => info.host_commands = matches!(policy, "talk" | "own"),
            _ => {}
        }
    }
    (!info.app_id.is_empty()).then_some(info)
}

/// The Flatpak this process runs in; none outside one. Read once: a start keeps the permissions it began with.
#[must_use]
pub fn info() -> Option<&'static Info> {
    static INFO: OnceLock<Option<Info>> = OnceLock::new();
    INFO.get_or_init(|| {
        if !cfg!(target_os = "linux") {
            return None;
        }
        parse(&std::fs::read_to_string("/.flatpak-info").ok()?)
    })
    .as_ref()
}

/// Whether this process is in a Flatpak that may start programs outside its sandbox.
#[must_use]
pub fn host_commands() -> bool {
    info().is_some_and(|info| info.host_commands)
}

/// `flatpak-spawn` for `program` outside the sandbox, which ends with this process. Its arguments are added to it.
#[must_use]
pub fn host_command(program: &str) -> Command {
    let mut command = Command::new("flatpak-spawn");
    command.args(["--host", "--watch-bus", program]);
    command
}

/// What `program` with `args` prints outside the sandbox, trimmed; none when it fails or prints nothing.
#[must_use]
pub fn host_output(program: &str, args: &[&str]) -> Option<String> {
    let out = host_command(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

#[cfg(test)]
#[path = "flatpak_tests.rs"]
mod tests;
