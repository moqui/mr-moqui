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

//! Enrolled SSH launch and forwarding (plan 08 §7, 21 §10.7): only a host with a pinned key, in batch mode, with
//! strict host checking and every forwarding off unless asked. The identity stays a secret reference for the broker.

use std::path::Path;

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{Refusal, SSH_HOST};
use crate::support::{int_of, text_of};

const KEY_TYPES: [&str; 4] = [
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
];

/// The `ssh` call for one launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: &'static str,
    pub args: Vec<String>,
    /// The line to write to the known-hosts file the args name.
    pub known_hosts: String,
    /// The identity's secret reference; the broker gives the key file. Never a key.
    pub identity_ref: Option<String>,
}

fn valid_target(target: &str) -> bool {
    let host = target.rsplit_once('@').map_or(target, |(_, h)| h);
    !target.is_empty()
        && !target.starts_with('-')
        && target.matches('@').count() <= 1
        && !host.is_empty()
        && target
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@'))
}

fn valid_pin(pin: &str) -> bool {
    let mut parts = pin.split(' ');
    let (Some(kind), Some(key), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    KEY_TYPES.contains(&kind)
        && !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
}

/// Quote one word for the remote shell.
#[must_use]
pub fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// What the call does on the host.
#[derive(Debug, Clone, Copy)]
pub enum Mode<'a> {
    /// Run a command. All forwarding is off.
    Command(&'a [String]),
    /// Run nothing: the local loopback port reaches the host's loopback port.
    Forward { local_port: u16, remote_port: u16 },
}

/// The call for `ssh_host_id` (purpose `launch`).
///
/// # Errors
///
/// A database error.
pub fn launch(
    facade: &EntityFacade,
    ssh_host_id: &str,
    mode: Mode<'_>,
    known_hosts_path: &Path,
) -> Result<Result<Launch, Refusal>, Error> {
    let Some(row) = facade
        .find(SSH_HOST)?
        .eq("sshHostId", Value::string(ssh_host_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Err(Refusal::NotFound));
    };
    if text_of(&row, "purposeEnumId").as_deref() != Some("launch") {
        return Ok(Err(Refusal::Invalid("purpose")));
    }
    let target = text_of(&row, "target").unwrap_or_default();
    if !valid_target(&target) {
        return Ok(Err(Refusal::Invalid("target")));
    }
    let Some(pin) = text_of(&row, "hostKeyPin").filter(|p| valid_pin(p)) else {
        return Ok(Err(Refusal::NotPinned));
    };
    let port = int_of(&row, "port").unwrap_or(22);
    if !(1..=65_535).contains(&port) {
        return Ok(Err(Refusal::Invalid("port")));
    }
    if matches!(mode, Mode::Command(c) if c.is_empty()) {
        return Ok(Err(Refusal::Invalid("command")));
    }
    let host = target.rsplit_once('@').map_or(target.as_str(), |(_, h)| h);
    let known_hosts = if port == 22 {
        format!("{host} {pin}")
    } else {
        format!("[{host}]:{port} {pin}")
    };
    let mut args: Vec<String> = [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "GlobalKnownHostsFile=/dev/null",
        "ForwardAgent=no",
        "ForwardX11=no",
        "PermitLocalCommand=no",
        "UpdateHostKeys=no",
        "IdentitiesOnly=yes",
    ]
    .iter()
    .flat_map(|o| ["-o".to_string(), (*o).to_string()])
    .collect();
    args.extend([
        "-o".into(),
        format!("UserKnownHostsFile={}", known_hosts_path.display()),
    ]);
    match mode {
        Mode::Command(command) => {
            args.extend(["-o".into(), "ClearAllForwardings=yes".into()]);
            args.extend(["-p".into(), port.to_string(), "--".into(), target.clone()]);
            args.push(command.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" "));
        }
        Mode::Forward {
            local_port,
            remote_port,
        } => {
            args.extend(["-o".into(), "ExitOnForwardFailure=yes".into(), "-N".into(), "-L".into()]);
            args.push(format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}"));
            args.extend(["-p".into(), port.to_string(), "--".into(), target.clone()]);
        }
    }
    Ok(Ok(Launch {
        program: "ssh",
        args,
        known_hosts,
        identity_ref: text_of(&row, "identitySecretRef"),
    }))
}
