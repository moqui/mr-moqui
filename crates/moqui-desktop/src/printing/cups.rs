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

//! CUPS via the system clients on Linux and macOS. Only installed destinations, no implicit default.

use super::{spool, Format, Native, Receipt, Spooler};
use std::path::Path;
use std::process::Command;

/// The system's own `lp` or `lpstat`, or a Flatpak's, whose runtime has none (linux/flatpak/org.moqui.desktop.yml).
fn client(name: &str) -> Command {
    let dir = if crate::os::flatpak::here() {
        "/app/bin"
    } else {
        "/usr/bin"
    };
    Command::new(Path::new(dir).join(name))
}

fn queues(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("printer ")?.split_whitespace().next())
        .filter(|name| !name.starts_with('-') && !name.contains(['/', '@']) && !name.chars().any(char::is_control))
        .map(str::to_owned)
        .collect()
}

fn command(queue: &str, role: &str, format: &Format, copies: u8) -> Command {
    let mut lp = client("lp");
    lp.env("LC_ALL", "C")
        .args(["-d", queue, "-n", &copies.to_string(), "-t", "MR Moqui"]);
    if format == &Format::Zpl {
        lp.args(["-o", "raw"]);
    } else {
        if role == "main" {
            lp.args([
                "-o",
                "print-color-mode=color",
                "-o",
                "fit-to-page",
                "-o",
                "print-scaling=fit",
            ]);
        } else {
            // A PNG's media is its own size. With print-scaling=none cups-filters ignores ppi, takes 200 and resamples
            // the bars of a barcode; with ppi alone, a pixel over the stock splits the label into pages. Fit does neither.
            let scaling = if matches!(format, Format::Png { .. }) {
                "fit"
            } else {
                "none"
            };
            lp.args([
                "-o",
                "print-color-mode=monochrome",
                "-o",
                &format!("print-scaling={scaling}"),
            ]);
        }
        if let Format::Pdf(Some((width, height))) = format {
            lp.args(["-o", &format!("media=Custom.{width}x{height}mm")]);
        }
        if let Format::Png { width, height, dpi } = format {
            lp.args([
                "-o",
                &format!("ppi={dpi}"),
                "-o",
                &format!("media=Custom.{width}x{height}mm"),
            ]);
        }
    }
    lp
}

impl Spooler for Native {
    fn installed(&self) -> Result<Vec<String>, String> {
        spool::run(client("lpstat").env("LC_ALL", "C").arg("-p"), None).map(|out| queues(&out))
    }

    fn submit(&self, queue: &str, role: &str, format: &Format, copies: u8, data: &[u8]) -> Receipt {
        let out = spool::run(&mut command(queue, role, format, copies), Some(data))?;
        Ok(out
            .strip_prefix("request id is ")
            .and_then(|s| s.split_whitespace().next())
            .map(str::to_owned))
    }
}

#[cfg(test)]
#[path = "cups_tests.rs"]
mod tests;
