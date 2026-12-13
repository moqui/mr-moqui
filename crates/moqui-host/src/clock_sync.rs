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

//! What the system's time service says of the clock, for moqui-core's [`moqui_core::service::clock_sync`]
//! (plans/archive/Chat-Mesh.md §4.2, CM15). On Linux: systemd-timesyncd's mark of a synchronized clock,
//! `/run/systemd/timesync/synchronized`; else `timedatectl show -p NTPSynchronized --value` (`/usr/bin`, `/bin`, then
//! the `PATH` as a last resort), run with no shell and given [`ASK_LIMIT`], which answers for chrony and ntpd too. Read at most once in [`KEEP`]. Elsewhere there is no
//! reading and the state is unknown.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_core::service::clock_sync::{set_source, Reading};

/// How long a reading is used before the next is taken: the clock is asked by every radio's session each minute.
const KEEP: Duration = Duration::from_secs(60);
/// The longest `timedatectl` may take.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const ASK_LIMIT: Duration = Duration::from_secs(2);

static LAST: Mutex<Option<(Instant, Option<Reading>)>> = Mutex::new(None);

/// Install the reading, once per process.
pub(crate) fn install() {
    set_source(read);
}

fn read() -> Option<Reading> {
    let mut last = moqui_lib::sync::lock(&LAST);
    if let Some((at, reading)) = last.as_ref() {
        if at.elapsed() < KEEP {
            return reading.clone();
        }
    }
    let reading = read_now();
    *last = Some((Instant::now(), reading.clone()));
    reading
}

#[cfg(target_os = "linux")]
fn read_now() -> Option<Reading> {
    if std::path::Path::new("/run/systemd/timesync/synchronized").exists() {
        return Some(Reading {
            timesyncd: true,
            timedatectl: None,
        });
    }
    Some(Reading {
        timesyncd: false,
        timedatectl: timedatectl(),
    })
}

#[cfg(not(target_os = "linux"))]
fn read_now() -> Option<Reading> {
    None
}

/// `timedatectl`'s `NTPSynchronized`, as it printed it; none when it is missing, failed or took past [`ASK_LIMIT`].
#[cfg(target_os = "linux")]
fn timedatectl() -> Option<String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    // the system's own first: a PATH entry ahead of them is not asked unless neither is there
    let program = ["/usr/bin/timedatectl", "/bin/timedatectl"]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .unwrap_or("timedatectl");
    let mut child = Command::new(program)
        .args(["show", "-p", "NTPSynchronized", "--value"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + ASK_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            // past its time, or its state unknown: ended, so no process is left behind
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    Some(text)
}
