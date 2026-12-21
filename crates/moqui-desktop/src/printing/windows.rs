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

//! Windows PowerShell runs only the bundled adapter. Queue names and document bytes travel as JSON
//! on stdin, never as commands or process arguments.

use super::{spool, Format, Native, Receipt, Spooler};
use base64::Engine;
use std::os::windows::process::CommandExt;
use std::process::Command;

fn command() -> Result<Command, String> {
    let root = std::env::var_os("SystemRoot").ok_or("Missing Windows system directory")?;
    let mut command = Command::new(std::path::Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    command
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", include_str!("windows.ps1")]);
    Ok(command)
}

impl Spooler for Native {
    fn installed(&self) -> Result<Vec<String>, String> {
        let output = spool::run(&mut command()?, None)?;
        serde_json::from_str(output.trim()).map_err(|_| "Invalid printer list".into())
    }

    fn submit(&self, queue: &str, role: &str, format: &Format, copies: u8, data: &[u8]) -> Receipt {
        let media = match format {
            Format::Png { width, height, .. } | Format::Pdf(Some((width, height))) => Some([width, height]),
            _ => None,
        };
        let job = serde_json::json!({
            "queue": queue, "label": role == "label", "format": format.name(), "copies": copies, "media": media,
            "data": base64::engine::general_purpose::STANDARD.encode(data),
        });
        let output = spool::run(&mut command()?, Some(job.to_string().as_bytes()))?;
        Ok(output.trim().parse::<u32>().ok().map(|id| id.to_string()))
    }
}
