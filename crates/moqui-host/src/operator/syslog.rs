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

//! The system's log (the journal, or syslog) as the place of the record of a command on the files of a runtime that is
//! another user's: its log files are in a directory which that user can change, so root neither writes nor makes a file
//! there.

use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::OnceLock;

/// Where a host's log takes lines: Linux, and macOS.
const SOCKETS: [&str; 2] = ["/dev/log", "/var/run/syslog"];

/// The facility `authpriv` (10) at the level warning (4), as syslog's priority writes them.
const PRIORITY: u8 = 10 * 8 + 4;

static LOG: OnceLock<UnixDatagram> = OnceLock::new();

/// Send the records of this process's operator commands to the system's log from now on: false when the host has none.
pub(super) fn open() -> bool {
    if LOG.get().is_none() {
        if let Some(socket) = SOCKETS.iter().find_map(|path| connect(Path::new(path)).ok()) {
            let _ = LOG.set(socket);
        }
    }
    LOG.get().is_some()
}

/// A line of the system's log, where [`open`] found one.
pub(super) fn write(line: &str) {
    if let Some(Err(err)) = LOG.get().map(|socket| send(socket, line)) {
        tracing::error!("The system's log did not take the record of this command ({err}): keep note of it");
    }
}

/// A log that does not take a line within two seconds is given up.
fn connect(path: &Path) -> std::io::Result<UnixDatagram> {
    let socket = UnixDatagram::unbound()?;
    socket.connect(path)?;
    socket.set_write_timeout(Some(std::time::Duration::from_secs(2)))?;
    Ok(socket)
}

fn send(socket: &UnixDatagram, line: &str) -> std::io::Result<usize> {
    socket.send(format!("<{PRIORITY}>moqui[{}]: {line}", std::process::id()).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reaches_the_systems_log_as_one_line_of_authpriv() {
        // a socket's path is short, so under /tmp
        let path = Path::new("/tmp").join(format!("moqui-syslog-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(connect(&path).is_err(), "no log there");
        let log = UnixDatagram::bind(&path).unwrap();
        send(
            &connect(&path).unwrap(),
            "Operator command \"export-seal\" by uid 0: done",
        )
        .unwrap();
        let mut taken = [0_u8; 200];
        let read = log.recv(&mut taken).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            std::str::from_utf8(&taken[..read]).unwrap(),
            format!(
                "<84>moqui[{}]: Operator command \"export-seal\" by uid 0: done",
                std::process::id()
            )
        );
    }
}
