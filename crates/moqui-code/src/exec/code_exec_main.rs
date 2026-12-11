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

//! `code-exec`: the command server of the `work` container (moqui_code::exec).
//!
//! | Variable | Meaning |
//! |---|---|
//! | `CODE_EXEC_SOCK` | The socket path (default `/run/moqui/exec.sock`). |
//! | `CODE_EXEC_ROOT` | The workspace root (default `/workspace`). |
//! | `CODE_EXEC_TASK_UIDS` | The peers that may spawn (default `1001`). |
//! | `CODE_EXEC_CONTROL_UIDS` | The peers that may set the attempt and revoke (default `1003`). |
//! | `CODE_EXEC_RUN_ID` | The first active attempt (optional). |
//!
//! `code-exec attempt <runId>` and `code-exec revoke` send one control request to the socket and exit.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::PathBuf;

#[cfg(unix)]
use moqui_code::exec::{control, parse_uids, Policy, Request, Server};

#[cfg(unix)]
fn var(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

#[cfg(unix)]
fn main() -> std::io::Result<()> {
    let socket = PathBuf::from(var("CODE_EXEC_SOCK", "/run/moqui/exec.sock"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["attempt", run_id] => {
            return control(
                &socket,
                &Request::Attempt {
                    run_id: (*run_id).to_owned(),
                },
            )
        }
        ["revoke"] => return control(&socket, &Request::Revoke),
        [] => {}
        _ => {
            eprintln!("usage: code-exec [attempt <runId> | revoke]");
            std::process::exit(2);
        }
    }
    let policy = Policy::new(
        PathBuf::from(var("CODE_EXEC_ROOT", "/workspace")),
        parse_uids(&var("CODE_EXEC_TASK_UIDS", "1001")),
        parse_uids(&var("CODE_EXEC_CONTROL_UIDS", "1003")),
    );
    let server = Server::new(policy);
    if let Ok(run_id) = std::env::var("CODE_EXEC_RUN_ID") {
        server.set_attempt(&run_id);
    }
    let _ = std::fs::remove_file(&socket);
    // limit: exec.spawn (the one listener of the pod)
    let listener = std::os::unix::net::UnixListener::bind(&socket)?;
    // SO_PEERCRED is the gate, so every UID in the pod may connect.
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o666))?;
    server.serve(&listener)
}

#[cfg(not(unix))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "code-exec requires Unix",
    ))
}
