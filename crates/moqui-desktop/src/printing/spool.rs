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

//! Run the platform printing utility without a shell or document files.

use super::UNCERTAIN;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) fn run(cmd: &mut Command, input: Option<&[u8]>) -> Result<String, String> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "System printing tools unavailable")?;
    let unknown = if input.is_some() {
        format!("{UNCERTAIN}Check the print queue before retrying")
    } else {
        "Could not list printers".into()
    };
    let mut stdin = child.stdin.take().ok_or_else(|| unknown.clone())?;
    let stdout = child.stdout.take().ok_or_else(|| unknown.clone())?;
    // Write and drain concurrently so a stalled printer service can be timed out even mid-write.
    let start = Instant::now();
    let limit = Duration::from_secs(if input.is_some() { 120 } else { 15 });
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(input.unwrap_or_default()));
        let reader = scope.spawn(move || {
            let mut text = String::new();
            stdout.take(1024 * 1024).read_to_string(&mut text).map(|_| text)
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(unknown);
                }
            }
        };
        if !status.success() || !matches!(writer.join(), Ok(Ok(()))) {
            return Err(unknown);
        }
        reader.join().ok().and_then(Result::ok).ok_or(unknown)
    })
}
