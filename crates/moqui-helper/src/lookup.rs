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

//! Where a helper's program is found (docs/interfaces/Mesh-Helper.md "The boundary", plans/archive/Media.md §2.3): a conf
//! setting names it (`chat/mesh@helper-command`, `media@helper-command`), by default the helper's own name. The default
//! is looked for beside the server's own executable first, where `./moq build` puts it, then on the `PATH`. The caller
//! reads the setting, so this module needs no framework.

use std::path::Path;

/// The program of mr-moqui's GPL helpers (moqui-gpl-helper), every setting's default.
pub const GPL_HELPER: &str = "moqui-gpl-helper";

/// The helper's program for the configured value `configured` (the setting as read) and the default name `default`:
/// with the setting empty or the default, `default` beside the server's own executable when it is there, else the name,
/// which the spawn looks up on the `PATH`. Any other value is used as it is. It is a program (a name on the `PATH` or a
/// path), never a command line: nothing in it is read as an argument.
pub fn helper_command(configured: &str, default: &str) -> String {
    let exe = std::env::current_exe().ok();
    helper_program(configured, default, exe.as_deref())
}

/// [`helper_command`] for the server's executable `exe`.
pub fn helper_program(configured: &str, default: &str, exe: Option<&Path>) -> String {
    let command = configured.trim();
    if !command.is_empty() && command != default {
        return command.to_string();
    }
    let file = format!("{default}{}", std::env::consts::EXE_SUFFIX);
    if let Some(beside) = exe.and_then(Path::parent).map(|dir| dir.join(file)) {
        if beside.is_file() {
            return beside.to_string_lossy().into_owned();
        }
    }
    default.to_string()
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;
