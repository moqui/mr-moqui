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

//! `moqui-sh`: the shell shim of the `agent` container (moqui_code::exec). It is first on PATH as `bash`, `sh` and
//! `zsh`, and `SHELL` names it. It runs nothing itself: it sends the arguments to `code-exec` in `work`.
//!
//! | Variable | Meaning |
//! |---|---|
//! | `MOQUI_EXEC_SOCK` | The socket path (default `/run/moqui/exec.sock`). |
//! | `MOQUI_RUN_ID` | The attempt of this harness. |
//! | `MOQUI_REAL_SHELL` | The shell in `work` (default `/bin/bash`). |

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_code::exec::{call, Spawn};

fn main() {
    let socket = PathBuf::from(std::env::var("MOQUI_EXEC_SOCK").unwrap_or_else(|_| "/run/moqui/exec.sock".to_owned()));
    let shell = std::env::var("MOQUI_REAL_SHELL").unwrap_or_else(|_| "/bin/bash".to_owned());
    let mut argv = vec![shell];
    argv.extend(std::env::args().skip(1));
    // code-exec keeps only its allow-list.
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let spawn = Spawn {
        spawn_id: format!("sh-{}-{}", std::process::id(), jiff::Timestamp::now().as_millisecond()),
        run_id: std::env::var("MOQUI_RUN_ID").unwrap_or_default(),
        argv,
        cwd: std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default(),
        env,
        ..Spawn::default()
    };
    let code = match call(
        &socket,
        &spawn,
        std::io::stdin(),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ) {
        Ok(outcome) => {
            if let moqui_code::exec::Outcome::Refused(reason) = &outcome {
                eprintln!("moqui-sh: refused: {reason:?}");
            }
            outcome.shell_code()
        }
        Err(err) => {
            eprintln!("moqui-sh: {err}");
            126
        }
    };
    std::process::exit(code);
}
